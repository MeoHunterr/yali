use std::time::Instant;

use iced::widget::markdown;
use yali_core::{
    ChatMessage, ConversationId, DownloadId, MessageId, RequestId, SiblingNav,
    parse_retrieval_badges,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingConfirm {
    DeleteConversation(ConversationId),
    DeleteModel(String),
    CancelDownload(DownloadId),
}

#[derive(Debug)]
pub struct MessageEntry {
    pub message: ChatMessage,
    pub markdown: markdown::Content,
    pub reasoning_expanded: bool,
    pub retrieval_badges: Vec<String>,
    pub sibling_nav: Option<SiblingNav>,
}

impl MessageEntry {
    pub fn from_message(message: ChatMessage) -> Self {
        let markdown = markdown::Content::parse(&message.content);
        let retrieval_badges = parse_retrieval_badges(&message.content);
        Self {
            message,
            markdown,
            reasoning_expanded: false,
            retrieval_badges,
            sibling_nav: None,
        }
    }

    pub fn with_sibling_nav(mut self, sibling_nav: Option<SiblingNav>) -> Self {
        self.sibling_nav = sibling_nav;
        self
    }
}

#[derive(Debug, Clone)]
pub struct ActiveStream {
    pub request_id: RequestId,
    pub conversation_id: ConversationId,
    pub assistant_message_id: MessageId,
    pub started_at: Instant,
    pub first_token_at: Option<Instant>,
    pub delta_chunks: u32,
    pub live_tps: f64,
    pub live_content: String,
    pub live_reasoning: String,
    pub reasoning_expanded: bool,
    pub reasoning_user_toggled: bool,
    pub pending_markdown: String,
    pub last_md_parse_at: Instant,
    pub in_code_fence: bool,
    pub fence_line_prefix: String,
}

impl ActiveStream {
    pub(crate) fn new(
        request_id: RequestId,
        conversation_id: ConversationId,
        assistant_message_id: MessageId,
    ) -> Self {
        let now = Instant::now();
        Self {
            request_id,
            conversation_id,
            assistant_message_id,
            started_at: now,
            first_token_at: None,
            delta_chunks: 0,
            live_tps: 0.0,
            live_content: String::new(),
            live_reasoning: String::new(),
            reasoning_expanded: true,
            reasoning_user_toggled: false,
            pending_markdown: String::new(),
            last_md_parse_at: now,
            in_code_fence: false,
            fence_line_prefix: String::new(),
        }
    }

    pub(crate) fn live_ttft_ms(&self) -> Option<u64> {
        self.first_token_at.map(|ft| {
            u64::try_from(ft.saturating_duration_since(self.started_at).as_millis())
                .unwrap_or(u64::MAX)
        })
    }

    pub(crate) fn track_code_fence(&mut self, delta: &str) -> bool {
        let mut closed_fence = false;
        for ch in delta.chars() {
            if ch == '\n' {
                if is_fence_delimiter(&self.fence_line_prefix) {
                    if self.in_code_fence {
                        closed_fence = true;
                    }
                    self.in_code_fence = !self.in_code_fence;
                }
                self.fence_line_prefix.clear();
            } else if self.fence_line_prefix.len() < 8 {
                self.fence_line_prefix.push(ch);
            }
        }
        closed_fence
    }
}

fn is_fence_delimiter(line_prefix: &str) -> bool {
    let trimmed = line_prefix.trim_start();
    trimmed.starts_with("```") || trimmed.starts_with("~~~")
}
