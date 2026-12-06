use std::time::Instant;

use iced::Task;
use iced::widget::{markdown, operation};
use yali_core::{ConversationId, MessageId, RequestId, StreamEvent, TokenMetrics};

use crate::message::{ActiveView, CoordinatorCommand, UiMessage};
use crate::state::{ActiveStream, AppState, now_unix_ms};
use crate::views::chat::CHAT_FEED_SCROLL_ID;

impl AppState {
    pub(crate) fn snap_chat_to_bottom(&self) -> Task<UiMessage> {
        if self.active_view == ActiveView::Chat && self.layout.chat_pinned_to_bottom {
            operation::snap_to_end(CHAT_FEED_SCROLL_ID)
        } else {
            Task::none()
        }
    }

    pub(crate) fn handle_stream_event_task(&mut self, event: StreamEvent) -> Task<UiMessage> {
        let should_scroll = matches!(
            event,
            StreamEvent::TokenDelta { .. }
                | StreamEvent::ReasoningDelta { .. }
                | StreamEvent::Completed { .. }
        );
        self.handle_stream_event(event);
        if should_scroll {
            self.snap_chat_to_bottom()
        } else {
            Task::none()
        }
    }

    pub(crate) fn handle_stream_event(&mut self, event: StreamEvent) {
        match event {
            StreamEvent::TokenDelta { request_id, delta } => {
                self.apply_token_delta(request_id, &delta);
            }
            StreamEvent::ReasoningDelta { request_id, delta } => {
                self.apply_reasoning_delta(request_id, &delta);
            }
            StreamEvent::UsageStats { request_id, stats } => {
                if let Some(stream) = self
                    .active_stream
                    .as_mut()
                    .filter(|s| s.request_id == request_id)
                {
                    stream.live_tps = stats.tokens_per_second;
                    let conv_id = stream.conversation_id.clone();
                    let msg_id = stream.assistant_message_id.clone();
                    self.set_message_metrics(&conv_id, &msg_id, TokenMetrics::from(stats));
                }
            }
            StreamEvent::Completed { request_id, .. } => {
                if let Some(stream) = self.take_matching_stream(request_id) {
                    self.complete_assistant_message(&stream);
                }
            }
            StreamEvent::Cancelled { request_id } => {
                if let Some(stream) = self.take_matching_stream(request_id) {
                    self.finalize_aborted_assistant_message(&stream);
                }
            }
            StreamEvent::Failed { request_id, error } => {
                self.show_error(error.to_string());
                if let Some(stream) = self.take_matching_stream(request_id) {
                    self.finalize_aborted_assistant_message(&stream);
                }
            }
        }
    }

    pub(crate) fn take_matching_stream(&mut self, request_id: RequestId) -> Option<ActiveStream> {
        if self
            .active_stream
            .as_ref()
            .is_some_and(|s| s.request_id == request_id)
        {
            self.active_stream.take()
        } else {
            None
        }
    }

    pub(crate) fn apply_token_delta(&mut self, request_id: RequestId, delta: &str) {
        if delta.is_empty() {
            return;
        }
        let Some((conv_id, msg_id)) = self.record_stream_activity(request_id, delta, false) else {
            return;
        };
        if let Some(conv) = self.conversations.iter_mut().find(|c| c.id == conv_id) {
            conv.updated_at_unix_ms = now_unix_ms().max(conv.updated_at_unix_ms);
            if let Some(msg) = conv.messages.iter_mut().find(|m| m.id == msg_id) {
                msg.content.push_str(delta);
            }
        }
        if self.active_conversation_id.as_ref() == Some(&conv_id)
            && let Some(entry) = self
                .active_entries
                .iter_mut()
                .rev()
                .find(|e| e.message.id == msg_id)
        {
            entry.message.content.push_str(delta);
            entry.markdown.push_str(delta);
            if entry.markdown.items().is_empty() && entry.message.content.len() <= 8192 {
                entry.markdown = markdown::Content::parse(&entry.message.content);
            }
        }
    }

    pub(crate) fn apply_reasoning_delta(&mut self, request_id: RequestId, delta: &str) {
        if delta.is_empty() {
            return;
        }
        let Some((conv_id, msg_id)) = self.record_stream_activity(request_id, delta, true) else {
            return;
        };
        if let Some(conv) = self.conversations.iter_mut().find(|c| c.id == conv_id)
            && let Some(msg) = conv.messages.iter_mut().find(|m| m.id == msg_id)
        {
            msg.reasoning_content
                .get_or_insert_with(String::new)
                .push_str(delta);
        }
        if self.active_conversation_id.as_ref() == Some(&conv_id)
            && let Some(entry) = self
                .active_entries
                .iter_mut()
                .rev()
                .find(|e| e.message.id == msg_id)
        {
            if entry.message.reasoning_content.is_none() {
                entry.reasoning_expanded = true;
            }
            entry
                .message
                .reasoning_content
                .get_or_insert_with(String::new)
                .push_str(delta);
        }
    }

    fn record_stream_activity(
        &mut self,
        request_id: RequestId,
        delta: &str,
        is_reasoning: bool,
    ) -> Option<(ConversationId, MessageId)> {
        let stream = self
            .active_stream
            .as_mut()
            .filter(|s| s.request_id == request_id)?;
        if is_reasoning {
            stream.live_reasoning.push_str(delta);
        } else {
            stream.live_content.push_str(delta);
        }
        let now = Instant::now();
        let first = *stream.first_token_at.get_or_insert(now);
        stream.delta_chunks = stream.delta_chunks.saturating_add(1);
        let decode_secs = now.saturating_duration_since(first).as_secs_f64();
        let window = if decode_secs >= 1e-3 {
            decode_secs
        } else {
            now.saturating_duration_since(stream.started_at)
                .as_secs_f64()
                .max(1e-3)
        };
        let tps = f64::from(stream.delta_chunks) / window;
        if tps.is_finite() {
            stream.live_tps = tps;
        }
        Some((
            stream.conversation_id.clone(),
            stream.assistant_message_id.clone(),
        ))
    }

    pub(crate) fn set_message_metrics(
        &mut self,
        conv_id: &ConversationId,
        msg_id: &MessageId,
        metrics: TokenMetrics,
    ) {
        if let Some(conv) = self.conversations.iter_mut().find(|c| &c.id == conv_id)
            && let Some(msg) = conv.messages.iter_mut().find(|m| &m.id == msg_id)
        {
            msg.metrics = Some(metrics.clone());
        }
        if self.active_conversation_id.as_ref() == Some(conv_id)
            && let Some(entry) = self
                .active_entries
                .iter_mut()
                .rev()
                .find(|e| &e.message.id == msg_id)
        {
            entry.message.metrics = Some(metrics);
        }
    }

    pub(crate) fn complete_assistant_message(&mut self, stream: &ActiveStream) {
        let elapsed_ms = u64::try_from(stream.started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
        let fallback_metrics = (stream.delta_chunks > 0).then_some(TokenMetrics {
            prompt_tokens: 0,
            completion_tokens: stream.delta_chunks,
            tokens_per_second: if stream.live_tps.is_finite() && stream.live_tps >= 0.0 {
                stream.live_tps
            } else {
                0.0
            },
            elapsed_ms,
        });

        let mut persisted = None;
        if let Some(conv) = self
            .conversations
            .iter_mut()
            .find(|c| c.id == stream.conversation_id)
            && let Some(msg) = conv
                .messages
                .iter_mut()
                .find(|m| m.id == stream.assistant_message_id)
        {
            if msg.metrics.is_none() {
                msg.metrics.clone_from(&fallback_metrics);
            }
            persisted = Some(msg.clone());
        }

        if let Some(metrics) = fallback_metrics
            && self.active_conversation_id.as_ref() == Some(&stream.conversation_id)
            && let Some(entry) = self
                .active_entries
                .iter_mut()
                .rev()
                .find(|e| e.message.id == stream.assistant_message_id)
            && entry.message.metrics.is_none()
        {
            entry.message.metrics = Some(metrics);
        }

        if let Some(message) = persisted {
            self.dispatch(CoordinatorCommand::PersistMessage(message));
        }
    }

    pub(crate) fn finalize_aborted_assistant_message(&mut self, stream: &ActiveStream) {
        let mut non_empty_message = None;
        if let Some(conv) = self
            .conversations
            .iter_mut()
            .find(|c| c.id == stream.conversation_id)
        {
            let has_text = conv
                .messages
                .iter()
                .find(|m| m.id == stream.assistant_message_id)
                .is_some_and(|m| {
                    !m.content.is_empty()
                        || m.reasoning_content
                            .as_deref()
                            .is_some_and(|r| !r.is_empty())
                });
            if has_text {
                non_empty_message = conv
                    .messages
                    .iter()
                    .find(|m| m.id == stream.assistant_message_id)
                    .cloned();
            } else {
                conv.messages
                    .retain(|m| m.id != stream.assistant_message_id);
            }
        }
        if non_empty_message.is_none()
            && self.active_conversation_id.as_ref() == Some(&stream.conversation_id)
        {
            self.active_entries
                .retain(|e| e.message.id != stream.assistant_message_id);
        }
        if let Some(message) = non_empty_message {
            self.dispatch(CoordinatorCommand::PersistMessage(message));
        }
    }
}
