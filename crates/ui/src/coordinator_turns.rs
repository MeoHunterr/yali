use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use tokio::sync::mpsc;
use yali_core::{
    ChatMessage, ConversationId, InferenceRequest, MessageId, RequestId, Role, StreamEvent,
    TokenMetrics,
};

use crate::coordinator::CoordinatorWorker;
use crate::coordinator_bootstrap::run_coordinator_task;
use crate::layout_state::format_model_attribution;
use crate::message::UiMessage;
use crate::state::now_unix_ms;

const MAX_COALESCED_DELTAS: u32 = 64;
const MAX_COALESCED_BYTES: usize = 16 * 1024;
const COALESCE_WINDOW: Duration = Duration::from_millis(14);

pub(crate) struct SubscriptionStream {
    rx: futures_mpsc::Receiver<UiMessage>,
    pending_tx: Option<futures_mpsc::Sender<UiMessage>>,
    worker_task: Option<tokio::task::JoinHandle<()>>,
}

impl SubscriptionStream {
    pub(crate) fn new(capacity: usize) -> Self {
        let (tx, rx) = futures_mpsc::channel(capacity);
        Self {
            rx,
            pending_tx: Some(tx),
            worker_task: None,
        }
    }
}

impl Drop for SubscriptionStream {
    fn drop(&mut self) {
        if let Some(task) = self.worker_task.take() {
            task.abort();
        }
    }
}

impl futures::Stream for SubscriptionStream {
    type Item = UiMessage;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if let Some(output) = self.pending_tx.take() {
            self.worker_task = Some(tokio::spawn(run_coordinator_task(output)));
        }
        Pin::new(&mut self.rx).poll_next(cx)
    }
}

pub(crate) struct InFlightTurn {
    conversation_id: ConversationId,
    assistant_message_id: MessageId,
    parent_id: Option<MessageId>,
    model_label: Option<String>,
    created_at_unix_ms: i64,
    started_at: Instant,
    first_token_at: Option<Instant>,
    content: String,
    reasoning_content: Option<String>,
    metrics: Option<TokenMetrics>,
    delta_chunks: u32,
}

impl InFlightTurn {
    pub(crate) fn new(
        conversation_id: ConversationId,
        assistant_message_id: MessageId,
        parent_id: Option<MessageId>,
        model_label: Option<String>,
        created_at_unix_ms: i64,
    ) -> Self {
        Self {
            conversation_id,
            assistant_message_id,
            parent_id,
            model_label,
            created_at_unix_ms,
            started_at: Instant::now(),
            first_token_at: None,
            content: String::new(),
            reasoning_content: None,
            metrics: None,
            delta_chunks: 0,
        }
    }

    fn record_token_batch(&mut self, delta: &str, count: u32) {
        if !delta.is_empty() {
            if self.first_token_at.is_none() {
                self.first_token_at = Some(Instant::now());
            }
            self.content.push_str(delta);
            self.delta_chunks = self.delta_chunks.saturating_add(count.max(1));
        }
    }

    fn record_reasoning_batch(&mut self, delta: &str, count: u32) {
        if !delta.is_empty() {
            if self.first_token_at.is_none() {
                self.first_token_at = Some(Instant::now());
            }
            self.reasoning_content
                .get_or_insert_with(String::new)
                .push_str(delta);
            self.delta_chunks = self.delta_chunks.saturating_add(count.max(1));
        }
    }

    fn live_ttft_ms(&self) -> Option<u64> {
        self.first_token_at.map(|ft| {
            u64::try_from(ft.saturating_duration_since(self.started_at).as_millis())
                .unwrap_or(u64::MAX)
        })
    }

    fn has_content(&self) -> bool {
        !self.content.is_empty()
            || self
                .reasoning_content
                .as_deref()
                .is_some_and(|r| !r.is_empty())
    }

    fn into_message(mut self, include_fallback_metrics: bool) -> ChatMessage {
        let ttft_ms = self.live_ttft_ms();
        if let Some(m) = self.metrics.as_mut()
            && m.ttft_ms.is_none()
        {
            m.ttft_ms = ttft_ms;
        }
        if include_fallback_metrics && self.metrics.is_none() && self.delta_chunks > 0 {
            let elapsed = self.started_at.elapsed();
            let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
            let secs = elapsed.as_secs_f64().max(1e-6);
            let tps = f64::from(self.delta_chunks) / secs;
            self.metrics = Some(TokenMetrics {
                prompt_tokens: 0,
                completion_tokens: self.delta_chunks,
                tokens_per_second: if tps.is_finite() { tps } else { 0.0 },
                elapsed_ms,
                ttft_ms,
            });
        }
        ChatMessage {
            id: self.assistant_message_id,
            conversation_id: self.conversation_id,
            parent_id: self.parent_id,
            role: Role::Assistant,
            content: self.content,
            images: Vec::new(),
            reasoning_content: self.reasoning_content,
            model_label: self.model_label,
            metrics: self.metrics,
            created_at_unix_ms: self.created_at_unix_ms,
        }
    }
}

impl CoordinatorWorker {
    pub(crate) async fn dispatch_core_send(
        &mut self,
        request_id: RequestId,
        conversation_id: ConversationId,
        model_id: String,
        content: String,
    ) -> Result<(), String> {
        let model = self
            .repo
            .get_model(&model_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("model not found: {model_id}"))?;
        let mut conv = self
            .repo
            .load_conversation(&conversation_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("conversation not found: {conversation_id}"))?;
        let (request, turn) = build_core_send_turn(
            request_id,
            &mut conv,
            model,
            content,
            self.offload_plans.get(&model_id).copied(),
        )?;
        self.in_flight_turns.insert(request_id, turn);
        self.start_stream(conv, request, false).await
    }

    pub(crate) async fn forward_coalesced_events(
        &mut self,
        first: StreamEvent,
        rx: &mut mpsc::Receiver<StreamEvent>,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) {
        if !is_delta_event(&first) {
            self.emit_stream_batch(first, 1, output).await;
            return;
        }
        let mut pending = first;
        let mut delta_count: u32 = 1;
        let deadline = tokio::time::Instant::now() + COALESCE_WINDOW;

        // Frame-pace rapid token chunks (~70 Hz max) while carrying the exact merged count so
        // live tok/s stays accurate and non-delta events flush immediately.
        while delta_count < MAX_COALESCED_DELTAS && delta_byte_len(&pending) < MAX_COALESCED_BYTES {
            let next = match rx.try_recv() {
                Ok(ev) => ev,
                Err(_) => match tokio::time::timeout_at(deadline, rx.recv()).await {
                    Ok(Some(ev)) => ev,
                    _ => break,
                },
            };
            if merge_delta(&mut pending, &next) {
                delta_count = delta_count.saturating_add(1);
                continue;
            }
            self.emit_stream_batch(pending, delta_count, output).await;
            if !is_delta_event(&next) {
                self.emit_stream_batch(next, 1, output).await;
                return;
            }
            pending = next;
            delta_count = 1;
        }
        self.emit_stream_batch(pending, delta_count, output).await;
    }

    async fn emit_stream_batch(
        &mut self,
        event: StreamEvent,
        delta_count: u32,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) {
        self.observe_stream_event(&event, delta_count).await;
        let msg = if delta_count > 1 {
            UiMessage::StreamBatch { event, delta_count }
        } else {
            UiMessage::Stream(event)
        };
        let _ = output.send(msg).await;
    }

    async fn observe_stream_event(&mut self, event: &StreamEvent, delta_count: u32) {
        match event {
            StreamEvent::TokenDelta { request_id, delta } => {
                if let Some(turn) = self.in_flight_turns.get_mut(request_id) {
                    turn.record_token_batch(delta, delta_count);
                }
            }
            StreamEvent::ReasoningDelta { request_id, delta } => {
                if let Some(turn) = self.in_flight_turns.get_mut(request_id) {
                    turn.record_reasoning_batch(delta, delta_count);
                }
            }
            StreamEvent::UsageStats { request_id, stats } => {
                if let Some(turn) = self.in_flight_turns.get_mut(request_id) {
                    turn.metrics = Some(TokenMetrics::from(stats.clone()));
                }
            }
            StreamEvent::Completed { request_id, .. } => {
                self.active_cancels.remove(request_id);
                if let Some(turn) = self.in_flight_turns.remove(request_id) {
                    let message = turn.into_message(true);
                    let _ = self.repo.append_message(&message).await;
                }
            }
            StreamEvent::Cancelled { request_id } | StreamEvent::Failed { request_id, .. } => {
                self.active_cancels.remove(request_id);
                if let Some(turn) = self.in_flight_turns.remove(request_id)
                    && turn.has_content()
                {
                    let message = turn.into_message(false);
                    let _ = self.repo.append_message(&message).await;
                }
            }
        }
    }
}

fn build_core_send_turn(
    request_id: RequestId,
    conv: &mut yali_core::Conversation,
    model: yali_core::ModelDescriptor,
    content: String,
    offload_plan: Option<yali_core::OffloadPlan>,
) -> Result<(InferenceRequest, InFlightTurn), String> {
    let now = now_unix_ms().max(conv.updated_at_unix_ms);
    let req_seq = request_id.as_u64();
    let user_msg_id =
        MessageId::new(format!("msg-user-{now}-{req_seq}")).map_err(|e| e.to_string())?;
    let asst_msg_id =
        MessageId::new(format!("msg-asst-{now}-{req_seq}")).map_err(|e| e.to_string())?;
    if conv.messages.is_empty() && crate::title_summary::is_default_chat_title(&conv.title) {
        conv.title = crate::title_summary::summarize_title(&content);
    }
    conv.normalize_linear_parents();
    let parent_for_user = conv.active_leaf().cloned();
    let model_label = Some(format_model_attribution(&model));
    conv.messages.push(ChatMessage {
        id: user_msg_id.clone(),
        conversation_id: conv.id.clone(),
        parent_id: parent_for_user,
        role: Role::User,
        content,
        images: Vec::new(),
        reasoning_content: None,
        model_label: None,
        metrics: None,
        created_at_unix_ms: now,
    });
    conv.active_leaf_id = Some(user_msg_id.clone());
    conv.updated_at_unix_ms = now;
    let history = conv
        .path_to_message(&user_msg_id)
        .unwrap_or_default()
        .into_iter()
        .cloned()
        .collect();
    let request = InferenceRequest {
        request_id,
        offload_plan,
        model,
        messages: history,
        params: conv.params.clone(),
    };
    let turn = InFlightTurn::new(
        conv.id.clone(),
        asst_msg_id,
        Some(user_msg_id),
        model_label,
        now.saturating_add(1),
    );
    Ok((request, turn))
}

const fn is_delta_event(event: &StreamEvent) -> bool {
    matches!(
        event,
        StreamEvent::TokenDelta { .. } | StreamEvent::ReasoningDelta { .. }
    )
}

fn delta_byte_len(event: &StreamEvent) -> usize {
    match event {
        StreamEvent::TokenDelta { delta, .. } | StreamEvent::ReasoningDelta { delta, .. } => {
            delta.len()
        }
        _ => 0,
    }
}

fn merge_delta(target: &mut StreamEvent, incoming: &StreamEvent) -> bool {
    match (target, incoming) {
        (
            StreamEvent::TokenDelta {
                request_id: r1,
                delta: d1,
            },
            StreamEvent::TokenDelta {
                request_id: r2,
                delta: d2,
            },
        ) if *r1 == *r2 => {
            d1.push_str(d2);
            true
        }
        (
            StreamEvent::ReasoningDelta {
                request_id: r1,
                delta: d1,
            },
            StreamEvent::ReasoningDelta {
                request_id: r2,
                delta: d2,
            },
        ) if *r1 == *r2 => {
            d1.push_str(d2);
            true
        }
        _ => false,
    }
}
