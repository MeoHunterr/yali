use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use serde::{Deserialize, Serialize};

use crate::api_server::ApiServerConfig;
use crate::chat::{ChatMessage, ConversationId, GenerationParams, TokenMetrics};
use crate::download::DownloadId;
use crate::engine::EngineBackend;
use crate::error::CoreError;
use crate::hardware::OffloadPlan;
use crate::hub::HubSearchQuery;
use crate::model::{BackendKind, ModelDescriptor};
use crate::theme::ThemeMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RequestId(u64);

impl RequestId {
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageStats {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub tokens_per_second: f64,
    pub elapsed_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_ms: Option<u64>,
}

impl From<UsageStats> for TokenMetrics {
    fn from(stats: UsageStats) -> Self {
        Self {
            prompt_tokens: stats.prompt_tokens,
            completion_tokens: stats.completion_tokens,
            tokens_per_second: stats.tokens_per_second,
            elapsed_ms: stats.elapsed_ms,
            ttft_ms: stats.ttft_ms,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AppCommand {
    CreateConversation {
        title: String,
        model_id: Option<String>,
        params: GenerationParams,
    },
    SelectConversation {
        conversation_id: ConversationId,
    },
    DeleteConversation {
        conversation_id: ConversationId,
    },
    UpdateGenerationParams {
        conversation_id: ConversationId,
        params: GenerationParams,
    },
    SendMessage {
        request_id: RequestId,
        conversation_id: ConversationId,
        model_id: String,
        content: String,
    },
    CancelGeneration {
        request_id: RequestId,
    },
    RefreshModels {
        backend: BackendKind,
    },
    SelectModel {
        conversation_id: ConversationId,
        model_id: String,
    },
    UnloadModel,
    ProbeHardware,
    SearchHub {
        query: HubSearchQuery,
    },
    InspectHubModel {
        repo_id: String,
    },
    PauseDownload {
        download_id: DownloadId,
    },
    ResumeDownload {
        download_id: DownloadId,
    },
    CancelDownload {
        download_id: DownloadId,
    },
    InstallEngine {
        backend: Option<EngineBackend>,
    },
    StartApiServer {
        config: ApiServerConfig,
    },
    StopApiServer,
    SetThemeMode {
        mode: ThemeMode,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    TokenDelta {
        request_id: RequestId,
        delta: String,
    },
    ReasoningDelta {
        request_id: RequestId,
        delta: String,
    },
    UsageStats {
        request_id: RequestId,
        stats: UsageStats,
    },
    Completed {
        request_id: RequestId,
        finish_reason: Option<String>,
    },
    Cancelled {
        request_id: RequestId,
    },
    Failed {
        request_id: RequestId,
        error: CoreError,
    },
}

impl StreamEvent {
    pub const fn request_id(&self) -> RequestId {
        match self {
            Self::TokenDelta { request_id, .. }
            | Self::ReasoningDelta { request_id, .. }
            | Self::UsageStats { request_id, .. }
            | Self::Completed { request_id, .. }
            | Self::Cancelled { request_id }
            | Self::Failed { request_id, .. } => *request_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InferenceRequest {
    pub request_id: RequestId,
    pub model: ModelDescriptor,
    pub messages: Vec<ChatMessage>,
    pub params: GenerationParams,
    pub offload_plan: Option<OffloadPlan>,
}

impl InferenceRequest {
    pub fn validate(&self) -> Result<(), CoreError> {
        self.model.validate()?;
        self.params.validate()?;
        if self.messages.is_empty() {
            return Err(CoreError::Validation(
                "inference request must include at least one message".to_owned(),
            ));
        }
        for message in &self.messages {
            message.validate()?;
        }
        if let Some(plan) = &self.offload_plan {
            plan.validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
struct CancelState {
    cancelled: AtomicBool,
    wakers: Mutex<Vec<Option<Waker>>>,
}

/// Cooperative async cancellation signal shared between coordinator and inference backends.
#[derive(Debug, Clone, Default)]
pub struct CancellationToken {
    state: Arc<CancelState>,
}

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.cancelled.load(Ordering::Acquire)
    }

    /// Marks the token as cancelled and wakes all awaiting futures.
    pub fn cancel(&self) {
        self.state.cancelled.store(true, Ordering::Release);
        let wakers = {
            let mut guard = match self.state.wakers.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            std::mem::take(&mut *guard)
        };
        for waker in wakers.into_iter().flatten() {
            waker.wake();
        }
    }

    /// Returns a future that resolves once `cancel` has been called.
    pub fn cancelled(&self) -> CancelledFuture {
        CancelledFuture {
            state: Arc::clone(&self.state),
            slot: None,
        }
    }
}

#[derive(Debug)]
pub struct CancelledFuture {
    state: Arc<CancelState>,
    slot: Option<usize>,
}

impl Future for CancelledFuture {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if this.state.cancelled.load(Ordering::Acquire) {
            return Poll::Ready(());
        }
        let mut guard = match this.state.wakers.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        // Re-check under the lock so a concurrent `cancel()` cannot miss this waker registration.
        if this.state.cancelled.load(Ordering::Acquire) {
            return Poll::Ready(());
        }
        let waker = cx.waker().clone();
        match this.slot {
            Some(idx) if idx < guard.len() => guard[idx] = Some(waker),
            _ => {
                if let Some(empty_idx) = guard.iter().position(Option::is_none) {
                    guard[empty_idx] = Some(waker);
                    this.slot = Some(empty_idx);
                } else {
                    guard.push(Some(waker));
                    this.slot = Some(guard.len() - 1);
                }
            }
        }
        Poll::Pending
    }
}

impl Drop for CancelledFuture {
    fn drop(&mut self) {
        if let Some(idx) = self.slot {
            let mut guard = match self.state.wakers.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            if idx < guard.len() {
                guard[idx] = None;
                while matches!(guard.last(), Some(None)) {
                    guard.pop();
                }
            }
        }
    }
}

#[cfg(test)]
mod cancel_leak_tests {
    use std::future::Future;
    use std::task::{Context, Waker};

    use super::CancellationToken;

    #[test]
    fn repeated_poll_and_drop_reuses_slots_without_linear_growth() {
        let token = CancellationToken::new();
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);

        let mut pinned_holder = Box::pin(token.cancelled());
        assert!(pinned_holder.as_mut().poll(&mut cx).is_pending());

        for _ in 0..2_000 {
            let mut ephemeral = Box::pin(token.cancelled());
            assert!(ephemeral.as_mut().poll(&mut cx).is_pending());
        }

        let len_with_holder = token
            .state
            .wakers
            .lock()
            .map_or(usize::MAX, |guard| guard.len());
        assert_eq!(len_with_holder, 1);

        drop(pinned_holder);
        let len_after_all = token
            .state
            .wakers
            .lock()
            .map_or(usize::MAX, |guard| guard.len());
        assert_eq!(len_after_all, 0);
    }
}
