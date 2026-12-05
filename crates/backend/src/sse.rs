use serde::Deserialize;
use thiserror::Error;

const MAX_SSE_BUFFER_BYTES: usize = 4 * 1024 * 1024;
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

#[derive(Debug, Default)]
pub struct SseParser {
    buffer: Vec<u8>,
    read_offset: usize,
    data_lines: Vec<String>,
    event_name: Option<String>,
    saw_first_line: bool,
    done: bool,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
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
                // Hold a chunk-final `\r` until the next read so split `\r\n` does not emit a spurious blank line.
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

        let raw_line = &slice[..line_end];
        let decoded =
            std::str::from_utf8(raw_line).map_err(|err| SseError::InvalidUtf8(err.to_string()))?;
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

        let (field, raw_value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };

        match field {
            "data" => {
                if self.data_lines.len() >= 1024 {
                    return Err(SseError::BufferLimitExceeded(MAX_SSE_BUFFER_BYTES));
                }
                self.data_lines.push(raw_value.to_owned());
            }
            "event" => {
                self.event_name = Some(raw_value.to_owned());
            }
            _ => {}
        }
        Ok(None)
    }

    fn dispatch_event(&mut self) -> Result<Vec<ParsedSseItem>, SseError> {
        let payload = self.data_lines.join("\n");
        self.data_lines.clear();
        let event_name = self.event_name.take();

        let trimmed = payload.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        if trimmed == "[DONE]" {
            self.done = true;
            return Ok(vec![ParsedSseItem::Done]);
        }
        if event_name.as_deref() == Some("error") {
            return Err(SseError::UpstreamError(extract_error_message(trimmed)));
        }
        parse_json_payload(trimmed)
    }
}

#[derive(Debug, Deserialize)]
struct ChatCompletionChunk {
    #[serde(default)]
    choices: Vec<StreamChoice>,
    usage: Option<RawUsage>,
    timings: Option<LlamaTimings>,
    error: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct StreamChoice {
    #[serde(default)]
    delta: ChoiceDelta,
    finish_reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct ChoiceDelta {
    content: Option<String>,
    reasoning_content: Option<String>,
    reasoning: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawUsage {
    #[serde(default)]
    prompt_tokens: u32,
    #[serde(default)]
    completion_tokens: u32,
}

#[derive(Debug, Deserialize)]
struct LlamaTimings {
    prompt_n: Option<u32>,
    predicted_n: Option<u32>,
}

pub(crate) fn extract_error_message(raw: &str) -> String {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) {
        if let Some(msg) = val
            .get("error")
            .and_then(|err| err.get("message").and_then(serde_json::Value::as_str))
        {
            return msg.to_owned();
        }
        if let Some(msg) = val.get("error").and_then(serde_json::Value::as_str) {
            return msg.to_owned();
        }
        if let Some(msg) = val.get("message").and_then(serde_json::Value::as_str) {
            return msg.to_owned();
        }
    }
    raw.trim().to_owned()
}

fn parse_json_payload(payload: &str) -> Result<Vec<ParsedSseItem>, SseError> {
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
        if let Some(reasoning) = choice.delta.reasoning_content.or(choice.delta.reasoning)
            && !reasoning.is_empty()
        {
            items.push(ParsedSseItem::ReasoningDelta(reasoning));
        }
        if let Some(content) = choice.delta.content
            && !content.is_empty()
        {
            items.push(ParsedSseItem::ContentDelta(content));
        }
        if let Some(reason) = choice.finish_reason
            && !reason.is_empty()
        {
            items.push(ParsedSseItem::FinishReason(reason));
        }
    }

    if let Some(usage) = chunk.usage {
        items.push(ParsedSseItem::Usage(TokenUsage {
            prompt_tokens: usage.prompt_tokens,
            completion_tokens: usage.completion_tokens,
        }));
    } else if let Some(timings) = chunk.timings
        && (timings.prompt_n.is_some() || timings.predicted_n.is_some())
    {
        items.push(ParsedSseItem::Usage(TokenUsage {
            prompt_tokens: timings.prompt_n.unwrap_or(0),
            completion_tokens: timings.predicted_n.unwrap_or(0),
        }));
    }

    Ok(items)
}
