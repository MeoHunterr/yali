use thiserror::Error;

pub(crate) use crate::sse_payload::extract_error_message;
use crate::sse_payload::{
    ChatCompletionChunk, ChoiceDelta, append_usage_items, is_complete_json_object,
};
use crate::think::ThinkTagSplitter;

const MAX_SSE_BUFFER_BYTES: usize = 4 * 1024 * 1024;
const MAX_SSE_DATA_LINES: usize = 1024;
const COMPACT_THRESHOLD_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SseError {
    #[error("invalid UTF-8 in SSE frame: {0}")]
    InvalidUtf8(String),

    #[error("invalid SSE JSON payload ({reason}): {payload}")]
    InvalidJson { payload: String, reason: String },

    #[error("upstream stream error: {0}")]
    UpstreamError(String),

    #[error("SSE frame exceeded {0} byte safety limit")]
    BufferLimitExceeded(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenUsage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedSseItem {
    ContentDelta(String),
    ReasoningDelta(String),
    Usage(TokenUsage),
    FinishReason(String),
    Done,
}

#[derive(Debug)]
pub struct SseParser {
    buffer: Vec<u8>,
    read_offset: usize,
    data_lines: Vec<String>,
    data_bytes: usize,
    event_name: Option<String>,
    saw_first_line: bool,
    thinking_enabled: bool,
    saw_native_reasoning: bool,
    think: ThinkTagSplitter,
    done: bool,
}

impl Default for SseParser {
    fn default() -> Self {
        Self::with_thinking(true)
    }
}

impl SseParser {
    pub fn new() -> Self {
        Self::with_thinking(true)
    }

    pub fn with_thinking(thinking_enabled: bool) -> Self {
        Self {
            buffer: Vec::new(),
            read_offset: 0,
            data_lines: Vec::new(),
            data_bytes: 0,
            event_name: None,
            saw_first_line: false,
            thinking_enabled,
            saw_native_reasoning: false,
            think: ThinkTagSplitter::with_thinking(thinking_enabled),
            done: false,
        }
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    pub fn push_bytes(&mut self, chunk: &[u8]) -> Result<Vec<ParsedSseItem>, SseError> {
        if self.done || chunk.is_empty() {
            return Ok(Vec::new());
        }
        let unread = self.buffer.len().saturating_sub(self.read_offset);
        if unread.saturating_add(chunk.len()) > MAX_SSE_BUFFER_BYTES {
            return Err(SseError::BufferLimitExceeded(MAX_SSE_BUFFER_BYTES));
        }
        self.buffer.extend_from_slice(chunk);
        self.drain_lines(false)
    }

    pub fn finish(&mut self) -> Result<Vec<ParsedSseItem>, SseError> {
        if self.done {
            return Ok(Vec::new());
        }
        let mut items = self.drain_lines(true)?;
        if !self.done && !self.data_lines.is_empty() {
            items.extend(self.dispatch_event()?);
        }
        if !self.done {
            self.think.finish(&mut items);
        }
        Ok(items)
    }

    fn drain_lines(&mut self, eof: bool) -> Result<Vec<ParsedSseItem>, SseError> {
        let mut items = Vec::new();
        while !self.done {
            let Some(line) = self.next_line(eof)? else {
                break;
            };
            if let Some(batch) = self.process_line(&line)? {
                items.extend(batch);
            }
        }
        self.compact_buffer();
        Ok(items)
    }

    fn next_line(&mut self, eof: bool) -> Result<Option<String>, SseError> {
        let slice = &self.buffer[self.read_offset..];
        let mut found: Option<(usize, usize)> = None;

        for (idx, &byte) in slice.iter().enumerate() {
            if byte == b'\n' {
                found = Some((idx, idx + 1));
                break;
            }
            if byte == b'\r' {
                if idx + 1 < slice.len() {
                    let next = if slice[idx + 1] == b'\n' {
                        idx + 2
                    } else {
                        idx + 1
                    };
                    found = Some((idx, next));
                    break;
                }
                if !eof {
                    return Ok(None);
                }
                found = Some((idx, idx + 1));
                break;
            }
        }

        let (line_end, next_rel) = match found {
            Some(pair) => pair,
            None if eof && !slice.is_empty() => (slice.len(), slice.len()),
            None => return Ok(None),
        };

        let decoded = std::str::from_utf8(&slice[..line_end])
            .map_err(|err| SseError::InvalidUtf8(err.to_string()))?;
        let cleaned = if !self.saw_first_line {
            self.saw_first_line = true;
            decoded.strip_prefix('\u{feff}').unwrap_or(decoded)
        } else {
            decoded
        };
        let owned = cleaned.to_owned();
        self.read_offset += next_rel;
        Ok(Some(owned))
    }

    fn compact_buffer(&mut self) {
        if self.read_offset == 0 {
            return;
        }
        if self.read_offset >= self.buffer.len() {
            self.buffer.clear();
            self.read_offset = 0;
        } else if self.read_offset >= COMPACT_THRESHOLD_BYTES {
            self.buffer.drain(..self.read_offset);
            self.read_offset = 0;
        }
    }

    fn process_line(&mut self, line: &str) -> Result<Option<Vec<ParsedSseItem>>, SseError> {
        if line.is_empty() {
            if self.data_lines.is_empty() {
                self.event_name = None;
                return Ok(None);
            }
            return self.dispatch_event().map(Some);
        }
        if line.starts_with(':') {
            return Ok(None);
        }
        let trimmed_line = line.trim();
        if self.data_lines.is_empty()
            && self.event_name.is_none()
            && is_complete_json_object(trimmed_line)
        {
            return self.parse_json_payload(trimmed_line).map(Some);
        }

        let (field, raw_value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };

        match field {
            "data" => self.handle_data_field(raw_value),
            "event" => {
                self.event_name = Some(raw_value.to_owned());
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn handle_data_field(
        &mut self,
        raw_value: &str,
    ) -> Result<Option<Vec<ParsedSseItem>>, SseError> {
        let trimmed = raw_value.trim();
        let mut prior = Vec::new();
        if !self.data_lines.is_empty() && (trimmed == "[DONE]" || is_complete_json_object(trimmed))
        {
            prior = self.dispatch_event()?;
        }
        let sep = usize::from(!self.data_lines.is_empty());
        let next_bytes = self
            .data_bytes
            .saturating_add(raw_value.len())
            .saturating_add(sep);
        if self.data_lines.len() >= MAX_SSE_DATA_LINES || next_bytes > MAX_SSE_BUFFER_BYTES {
            return Err(SseError::BufferLimitExceeded(MAX_SSE_BUFFER_BYTES));
        }
        self.data_lines.push(raw_value.to_owned());
        self.data_bytes = next_bytes;
        if self.can_flush_immediately(trimmed) {
            let mut now = self.dispatch_event()?;
            if prior.is_empty() {
                return Ok(Some(now));
            }
            prior.append(&mut now);
            return Ok(Some(prior));
        }
        Ok((!prior.is_empty()).then_some(prior))
    }

    fn can_flush_immediately(&self, latest_trimmed: &str) -> bool {
        if latest_trimmed == "[DONE]" {
            return true;
        }
        if self.event_name.as_deref() == Some("error") {
            return !latest_trimmed.is_empty()
                && (!latest_trimmed.starts_with('{') || is_complete_json_object(latest_trimmed));
        }
        self.event_name.is_none()
            && self.data_lines.len() == 1
            && is_complete_json_object(latest_trimmed)
    }

    fn dispatch_event(&mut self) -> Result<Vec<ParsedSseItem>, SseError> {
        let payload = self.data_lines.join("\n");
        self.data_lines.clear();
        self.data_bytes = 0;
        let event_name = self.event_name.take();

        let trimmed = payload.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        if trimmed == "[DONE]" {
            let mut items = Vec::new();
            self.think.finish(&mut items);
            self.done = true;
            items.push(ParsedSseItem::Done);
            return Ok(items);
        }
        if event_name.as_deref() == Some("error") {
            return Err(SseError::UpstreamError(extract_error_message(trimmed)));
        }
        self.parse_json_payload(trimmed)
    }

    fn parse_json_payload(&mut self, payload: &str) -> Result<Vec<ParsedSseItem>, SseError> {
        let chunk: ChatCompletionChunk =
            serde_json::from_str(payload).map_err(|err| SseError::InvalidJson {
                payload: payload.chars().take(240).collect(),
                reason: err.to_string(),
            })?;

        if let Some(err_val) = chunk.error
            && !err_val.is_null()
        {
            return Err(SseError::UpstreamError(extract_error_message(payload)));
        }

        let mut items = Vec::new();
        for choice in chunk.choices {
            self.push_delta_items(choice.delta, choice.finish_reason, &mut items);
        }
        if let Some(msg) = chunk.message {
            let finish = chunk.done.unwrap_or(false).then(|| "stop".to_owned());
            self.push_delta_items(msg, finish, &mut items);
        }
        append_usage_items(
            chunk.usage,
            chunk.timings,
            chunk.prompt_eval_count,
            chunk.eval_count,
            &mut items,
        );
        if chunk.done == Some(true) {
            self.think.finish(&mut items);
            self.done = true;
            items.push(ParsedSseItem::Done);
        }
        Ok(items)
    }

    fn push_delta_items(
        &mut self,
        delta: ChoiceDelta,
        finish_reason: Option<String>,
        items: &mut Vec<ParsedSseItem>,
    ) {
        if self.thinking_enabled
            && let Some(reasoning) = delta
                .reasoning_content
                .or(delta.reasoning)
                .or(delta.thinking)
            && !reasoning.is_empty()
            && (self.saw_native_reasoning || !reasoning.trim().is_empty())
        {
            self.saw_native_reasoning = true;
            self.think.note_native_reasoning(items);
            items.push(ParsedSseItem::ReasoningDelta(reasoning));
        }
        if let Some(content) = delta.content
            && !content.is_empty()
        {
            self.think.push_content(&content, items);
        }
        if let Some(reason) = finish_reason
            && !reason.is_empty()
        {
            self.think.finish(items);
            items.push(ParsedSseItem::FinishReason(reason));
        }
    }
}
