use std::time::{Duration, Instant};

use iced::Task;
use iced::widget::{markdown, operation};
use yali_core::{ConversationId, MessageId, RequestId, StreamEvent, TokenMetrics};

use crate::message::{ActiveView, CoordinatorCommand, UiMessage};
use crate::state::{ActiveStream, AppState, now_unix_ms};
use crate::views::chat::CHAT_FEED_SCROLL_ID;

const CODE_FENCE_PARSE_INTERVAL: Duration = Duration::from_millis(240);
const CODE_FENCE_DEFER_BYTES: usize = 2048;

impl AppState {
    pub(crate) fn snap_chat_to_bottom(&self) -> Task<UiMessage> {
        if self.active_view == ActiveView::Chat
            && self.settings.auto_scroll_while_generating
            && self.layout.chat_pinned_to_bottom
        {
            operation::snap_to_end(CHAT_FEED_SCROLL_ID)
        } else {
            Task::none()
        }
    }

    pub(crate) fn handle_stream_event_task(
        &mut self,
        event: StreamEvent,
        delta_count: u32,
    ) -> Task<UiMessage> {
        let should_scroll = matches!(
            event,
            StreamEvent::TokenDelta { .. }
                | StreamEvent::ReasoningDelta { .. }
                | StreamEvent::Completed { .. }
        );
        self.handle_stream_event(event, delta_count);
        if should_scroll {
            self.snap_chat_to_bottom()
        } else {
            Task::none()
        }
    }

    pub(crate) fn handle_stream_event(&mut self, event: StreamEvent, delta_count: u32) {
        match event {
            StreamEvent::TokenDelta { request_id, delta } => {
                self.apply_token_delta(request_id, &delta, delta_count);
            }
            StreamEvent::ReasoningDelta { request_id, delta } => {
                self.apply_reasoning_delta(request_id, &delta, delta_count);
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
                    let mut metrics = TokenMetrics::from(stats);
                    if metrics.ttft_ms.is_none() {
                        metrics.ttft_ms = stream.live_ttft_ms();
                    }
                    self.set_message_metrics(&conv_id, &msg_id, metrics);
                }
            }
            StreamEvent::Completed { request_id, .. } => {
                if let Some(stream) = self.take_matching_stream(request_id) {
                    self.flush_final_markdown(&stream);
                    self.complete_assistant_message(&stream);
                }
            }
            StreamEvent::Cancelled { request_id } => {
                if let Some(stream) = self.take_matching_stream(request_id) {
                    self.flush_final_markdown(&stream);
                    self.finalize_aborted_assistant_message(&stream);
                }
            }
            StreamEvent::Failed { request_id, error } => {
                self.show_error(error.to_string());
                if let Some(stream) = self.take_matching_stream(request_id) {
                    self.flush_final_markdown(&stream);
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

    pub(crate) fn apply_token_delta(&mut self, request_id: RequestId, delta: &str, count: u32) {
        if delta.is_empty() {
            return;
        }
        let Some((conv_id, msg_id, auto_collapsed, flush_chunk)) =
            self.record_token_activity(request_id, delta, count)
        else {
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
            if auto_collapsed {
                entry.reasoning_expanded = false;
            }
            entry.message.content.push_str(delta);
            if let Some(chunk) = flush_chunk {
                entry.markdown.push_str(&chunk);
                if entry.markdown.items().is_empty() && entry.message.content.len() <= 8192 {
                    entry.markdown = markdown::Content::parse(&entry.message.content);
                }
            }
        }
    }

    fn record_token_activity(
        &mut self,
        request_id: RequestId,
        delta: &str,
        count: u32,
    ) -> Option<(ConversationId, MessageId, bool, Option<String>)> {
        let auto_collapse = self.settings.auto_collapse_reasoning_on_answer;
        let stream = self
            .active_stream
            .as_mut()
            .filter(|s| s.request_id == request_id)?;
        stream.live_content.push_str(delta);
        let auto_collapsed = if auto_collapse
            && !stream.reasoning_user_toggled
            && stream.reasoning_expanded
            && !stream.live_reasoning.is_empty()
        {
            stream.reasoning_expanded = false;
            true
        } else {
            false
        };
        update_stream_tps(stream, count);

        let closed_fence = stream.track_code_fence(delta);
        stream.pending_markdown.push_str(delta);
        let now = Instant::now();
        // Inside an open fenced code block, iced::markdown::Content::push_str re-highlights the
        // entire block from line 0; defer large in-flight code tails until fence close or stream end.
        let should_flush = if !stream.in_code_fence || closed_fence {
            true
        } else {
            stream.pending_markdown.len() <= CODE_FENCE_DEFER_BYTES
                && now.saturating_duration_since(stream.last_md_parse_at)
                    >= CODE_FENCE_PARSE_INTERVAL
        };
        let flush_chunk = if should_flush {
            stream.last_md_parse_at = now;
            Some(std::mem::take(&mut stream.pending_markdown))
        } else {
            None
        };
        Some((
            stream.conversation_id.clone(),
            stream.assistant_message_id.clone(),
            auto_collapsed,
            flush_chunk,
        ))
    }

    fn flush_final_markdown(&mut self, stream: &ActiveStream) {
        if stream.pending_markdown.is_empty() {
            return;
        }
        if self.active_conversation_id.as_ref() == Some(&stream.conversation_id)
            && let Some(entry) = self
                .active_entries
                .iter_mut()
                .rev()
                .find(|e| e.message.id == stream.assistant_message_id)
        {
            entry.markdown.push_str(&stream.pending_markdown);
            if entry.markdown.items().is_empty() && !entry.message.content.is_empty() {
                entry.markdown = markdown::Content::parse(&entry.message.content);
            }
        }
    }

    pub(crate) fn apply_reasoning_delta(&mut self, request_id: RequestId, delta: &str, count: u32) {
        if delta.is_empty() {
            return;
        }
        let Some((conv_id, msg_id)) = self.record_reasoning_activity(request_id, delta, count)
        else {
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

    fn record_reasoning_activity(
        &mut self,
        request_id: RequestId,
        delta: &str,
        count: u32,
    ) -> Option<(ConversationId, MessageId)> {
        let stream = self
            .active_stream
            .as_mut()
            .filter(|s| s.request_id == request_id)?;
        stream.live_reasoning.push_str(delta);
        update_stream_tps(stream, count);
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
            ttft_ms: stream.live_ttft_ms(),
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
                let removed_parent = conv
                    .messages
                    .iter()
                    .find(|m| m.id == stream.assistant_message_id)
                    .and_then(|m| m.parent_id.clone());
                conv.messages
                    .retain(|m| m.id != stream.assistant_message_id);
                if conv.active_leaf_id.as_ref() == Some(&stream.assistant_message_id) {
                    conv.active_leaf_id = removed_parent
                        .and_then(|pid| conv.deepest_leaf_under(&pid, None))
                        .or_else(|| conv.messages.last().map(|m| m.id.clone()));
                }
            }
        }
        if non_empty_message.is_none()
            && self.active_conversation_id.as_ref() == Some(&stream.conversation_id)
        {
            self.rebuild_active_entries();
        }
        if let Some(message) = non_empty_message {
            self.dispatch(CoordinatorCommand::PersistMessage(message));
        }
    }
}

fn update_stream_tps(stream: &mut ActiveStream, count: u32) {
    let now = Instant::now();
    let first = *stream.first_token_at.get_or_insert(now);
    stream.delta_chunks = stream.delta_chunks.saturating_add(count.max(1));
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
}
