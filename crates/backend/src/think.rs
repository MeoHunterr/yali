use crate::sse::ParsedSseItem;

const OPEN_TAG: &str = "<think>";
const CLOSE_TAG: &str = "</think>";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum ThinkMode {
    #[default]
    Initial,
    InsideThink,
    Passthrough,
}

#[derive(Debug)]
pub(crate) struct ThinkTagSplitter {
    mode: ThinkMode,
    buffer: String,
    thinking_enabled: bool,
    emitted_thought: bool,
}

impl Default for ThinkTagSplitter {
    fn default() -> Self {
        Self::with_thinking(true)
    }
}

impl ThinkTagSplitter {
    pub(crate) const fn with_thinking(thinking_enabled: bool) -> Self {
        Self {
            mode: ThinkMode::Initial,
            buffer: String::new(),
            thinking_enabled,
            emitted_thought: false,
        }
    }

    pub(crate) fn note_native_reasoning(&mut self, out: &mut Vec<ParsedSseItem>) {
        if self.mode == ThinkMode::Initial && !self.buffer.is_empty() {
            let buffered = std::mem::take(&mut self.buffer);
            out.push(ParsedSseItem::ContentDelta(buffered));
        }
        self.mode = ThinkMode::Passthrough;
    }

    pub(crate) fn push_content(&mut self, chunk: &str, out: &mut Vec<ParsedSseItem>) {
        if chunk.is_empty() {
            return;
        }
        match self.mode {
            ThinkMode::Passthrough => out.push(ParsedSseItem::ContentDelta(chunk.to_owned())),
            ThinkMode::Initial => self.push_initial(chunk, out),
            ThinkMode::InsideThink => {
                self.buffer.push_str(chunk);
                self.drain_inside_think(out);
            }
        }
    }

    pub(crate) fn finish(&mut self, out: &mut Vec<ParsedSseItem>) {
        if self.buffer.is_empty() {
            return;
        }
        let leftover = std::mem::take(&mut self.buffer);
        match self.mode {
            ThinkMode::InsideThink => {
                if self.thinking_enabled && (self.emitted_thought || !leftover.trim().is_empty()) {
                    self.emitted_thought = true;
                    out.push(ParsedSseItem::ReasoningDelta(leftover));
                }
            }
            ThinkMode::Initial | ThinkMode::Passthrough => {
                out.push(ParsedSseItem::ContentDelta(leftover));
            }
        }
        self.mode = ThinkMode::Passthrough;
    }

    fn push_initial(&mut self, chunk: &str, out: &mut Vec<ParsedSseItem>) {
        self.buffer.push_str(chunk);
        let trimmed = self.buffer.trim_start_matches([' ', '\t', '\r', '\n']);
        if trimmed.is_empty() {
            if self.buffer.len() > 4 {
                self.mode = ThinkMode::Passthrough;
                let buffered = std::mem::take(&mut self.buffer);
                out.push(ParsedSseItem::ContentDelta(buffered));
            }
            return;
        }
        if let Some(after_open) = trimmed.strip_prefix(OPEN_TAG) {
            let clean = after_open
                .strip_prefix("\r\n")
                .or_else(|| after_open.strip_prefix('\n'))
                .unwrap_or(after_open)
                .to_owned();
            self.buffer = clean;
            self.mode = ThinkMode::InsideThink;
            self.drain_inside_think(out);
            return;
        }
        if OPEN_TAG.starts_with(trimmed) {
            return;
        }
        self.mode = ThinkMode::Passthrough;
        let buffered = std::mem::take(&mut self.buffer);
        out.push(ParsedSseItem::ContentDelta(buffered));
    }

    fn drain_inside_think(&mut self, out: &mut Vec<ParsedSseItem>) {
        if let Some(close_idx) = self.buffer.find(CLOSE_TAG) {
            let thought = &self.buffer[..close_idx];
            if self.thinking_enabled
                && (self.emitted_thought || !thought.trim().is_empty())
                && !thought.is_empty()
            {
                self.emitted_thought = true;
                out.push(ParsedSseItem::ReasoningDelta(thought.to_owned()));
            }
            let after_close = &self.buffer[close_idx + CLOSE_TAG.len()..];
            let answer = after_close.trim_start_matches(['\r', '\n']).to_owned();
            self.buffer.clear();
            self.mode = ThinkMode::Passthrough;
            if !answer.is_empty() {
                out.push(ParsedSseItem::ContentDelta(answer));
            }
            return;
        }

        if !self.thinking_enabled {
            let hold_bytes = trailing_close_tag_prefix(&self.buffer);
            let discard_end = self.buffer.len().saturating_sub(hold_bytes);
            if discard_end > 0 {
                self.buffer.drain(..discard_end);
            }
            return;
        }

        let hold_bytes = trailing_close_tag_prefix(&self.buffer);
        let emit_end = self.buffer.len().saturating_sub(hold_bytes);
        if emit_end > 0 && (self.emitted_thought || !self.buffer[..emit_end].trim().is_empty()) {
            let ready = self.buffer[..emit_end].to_owned();
            self.buffer.drain(..emit_end);
            self.emitted_thought = true;
            out.push(ParsedSseItem::ReasoningDelta(ready));
        }
    }
}

fn trailing_close_tag_prefix(text: &str) -> usize {
    let max_len = (CLOSE_TAG.len() - 1).min(text.len());
    for candidate_len in (1..=max_len).rev() {
        let start = text.len() - candidate_len;
        if text.is_char_boundary(start) && CLOSE_TAG.starts_with(&text[start..]) {
            return candidate_len;
        }
    }
    0
}
