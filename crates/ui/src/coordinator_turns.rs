use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Instant;

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use tokio::sync::mpsc;
use yali_core::{ChatMessage, ConversationId, MessageId, Role, StreamEvent, TokenMetrics};

use crate::coordinator::CoordinatorWorker;
use crate::coordinator_bootstrap::run_coordinator_task;
use crate::message::UiMessage;

const MAX_COALESCED_DELTAS: usize = 8;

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
    created_at_unix_ms: i64,
    started_at: Instant,
    content: String,
    reasoning_content: Option<String>,
    metrics: Option<TokenMetrics>,
    delta_chunks: u32,
}

impl InFlightTurn {
    pub(crate) fn new(
        conversation_id: ConversationId,
        assistant_message_id: MessageId,
        created_at_unix_ms: i64,
    ) -> Self {
        Self {
            conversation_id,
            assistant_message_id,
            created_at_unix_ms,
            started_at: Instant::now(),
            content: String::new(),
            reasoning_content: None,
            metrics: None,
            delta_chunks: 0,
        }
    }

    fn record_token(&mut self, delta: &str) {
        if !delta.is_empty() {
            self.content.push_str(delta);
            self.delta_chunks = self.delta_chunks.saturating_add(1);
        }
    }

    fn record_reasoning(&mut self, delta: &str) {
        if !delta.is_empty() {
            self.reasoning_content
                .get_or_insert_with(String::new)
                .push_str(delta);
            self.delta_chunks = self.delta_chunks.saturating_add(1);
        }
    }

    fn has_content(&self) -> bool {
        !self.content.is_empty()
            || self
                .reasoning_content
                .as_deref()
                .is_some_and(|r| !r.is_empty())
    }

    fn into_message(mut self, include_fallback_metrics: bool) -> ChatMessage {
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
            });
        }
        ChatMessage {
            id: self.assistant_message_id,
            conversation_id: self.conversation_id,
            role: Role::Assistant,
            content: self.content,
            images: Vec::new(),
            reasoning_content: self.reasoning_content,
            metrics: self.metrics,
            created_at_unix_ms: self.created_at_unix_ms,
        }
    }
}

impl CoordinatorWorker {
    pub(crate) async fn forward_coalesced_events(
        &mut self,
        first: StreamEvent,
        rx: &mut mpsc::Receiver<StreamEvent>,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) {
        let mut pending = first;
        // Drain only already-queued chunks in a small batch so live tokens render per frame
        // without starving cancellation or UI events.
        for _ in 0..MAX_COALESCED_DELTAS {
            let Ok(next) = rx.try_recv() else {
                break;
            };
            match (&mut pending, next) {
                (
                    StreamEvent::TokenDelta {
                        request_id: r1,
                        delta: d1,
                    },
                    StreamEvent::TokenDelta {
                        request_id: r2,
                        delta: d2,
                    },
                ) if *r1 == r2 => d1.push_str(&d2),
                (
                    StreamEvent::ReasoningDelta {
                        request_id: r1,
                        delta: d1,
                    },
                    StreamEvent::ReasoningDelta {
                        request_id: r2,
                        delta: d2,
                    },
                ) if *r1 == r2 => d1.push_str(&d2),
                (_, other) => {
                    self.observe_stream_event(&pending).await;
                    let _ = output.send(UiMessage::Stream(pending)).await;
                    pending = other;
                }
            }
        }
        self.observe_stream_event(&pending).await;
        let _ = output.send(UiMessage::Stream(pending)).await;
    }

    async fn observe_stream_event(&mut self, event: &StreamEvent) {
        match event {
            StreamEvent::TokenDelta { request_id, delta } => {
                if let Some(turn) = self.in_flight_turns.get_mut(request_id) {
                    turn.record_token(delta);
                }
            }
            StreamEvent::ReasoningDelta { request_id, delta } => {
                if let Some(turn) = self.in_flight_turns.get_mut(request_id) {
                    turn.record_reasoning(delta);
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
