use std::fmt;
use std::sync::Arc;
use std::time::Instant;

use tokio::sync::{mpsc, watch};
use yali_core::{
    BackendKind, BoxFuture, CancellationToken, CoreError, EventSink, StreamEvent, UsageStats,
};

#[derive(Clone, PartialEq, Eq)]
pub struct EndpointConfig {
    pub base_url: String,
    pub api_key: Option<String>,
}

impl fmt::Debug for EndpointConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EndpointConfig")
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

impl EndpointConfig {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            api_key: None,
        }
    }

    pub fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        let key = api_key.into();
        self.api_key = if key.trim().is_empty() {
            None
        } else {
            Some(key)
        };
        self
    }
}

#[derive(Debug, Clone)]
pub struct MpscEventSink {
    sender: mpsc::Sender<StreamEvent>,
}

impl MpscEventSink {
    pub fn new(sender: mpsc::Sender<StreamEvent>) -> Self {
        Self { sender }
    }
}

impl EventSink for MpscEventSink {
    fn send(&self, event: StreamEvent) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async move {
            self.sender
                .send(event)
                .await
                .map_err(|_| CoreError::ChannelClosed)
        })
    }
}

pub fn bounded_event_channel(capacity: usize) -> (Arc<MpscEventSink>, mpsc::Receiver<StreamEvent>) {
    let (tx, rx) = mpsc::channel(capacity.max(1));
    (Arc::new(MpscEventSink::new(tx)), rx)
}

#[derive(Debug, Clone, Default)]
pub struct CancelSignal {
    token: CancellationToken,
    watch_rx: Option<watch::Receiver<bool>>,
}

impl CancelSignal {
    pub fn from_token(token: CancellationToken) -> Self {
        Self {
            token,
            watch_rx: None,
        }
    }

    pub fn from_watch(watch_rx: watch::Receiver<bool>) -> Self {
        Self {
            token: CancellationToken::new(),
            watch_rx: Some(watch_rx),
        }
    }

    pub fn with_watch(mut self, watch_rx: watch::Receiver<bool>) -> Self {
        self.watch_rx = Some(watch_rx);
        self
    }

    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled() || self.watch_rx.as_ref().is_some_and(|rx| *rx.borrow())
    }

    pub async fn cancelled(&mut self) {
        if self.is_cancelled() {
            return;
        }
        let token = self.token.clone();
        let watch_rx = self.watch_rx.as_mut();
        tokio::select! {
            biased;
            () = token.cancelled() => {}
            () = wait_watch_cancelled(watch_rx) => {}
        }
    }
}

impl From<CancellationToken> for CancelSignal {
    fn from(token: CancellationToken) -> Self {
        Self::from_token(token)
    }
}

impl From<watch::Receiver<bool>> for CancelSignal {
    fn from(watch_rx: watch::Receiver<bool>) -> Self {
        Self::from_watch(watch_rx)
    }
}

async fn wait_watch_cancelled(watch_rx: Option<&mut watch::Receiver<bool>>) {
    let Some(rx) = watch_rx else {
        std::future::pending::<()>().await;
        return;
    };
    loop {
        if *rx.borrow_and_update() {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
            return;
        }
    }
}

#[derive(Debug)]
pub(crate) struct StreamTimingTracker {
    started_at: Instant,
    first_token_at: Option<Instant>,
    pub(crate) observed_deltas: u32,
    pub(crate) emitted_usage: bool,
    pub(crate) finish_reason: Option<String>,
}

impl StreamTimingTracker {
    pub(crate) fn new(started_at: Instant) -> Self {
        Self {
            started_at,
            first_token_at: None,
            observed_deltas: 0,
            emitted_usage: false,
            finish_reason: None,
        }
    }

    pub(crate) fn record_delta(&mut self, now: Instant) {
        if self.first_token_at.is_none() {
            self.first_token_at = Some(now);
        }
        self.observed_deltas = self.observed_deltas.saturating_add(1);
    }

    pub(crate) fn build_stats(
        &mut self,
        prompt_tokens: u32,
        completion_tokens: u32,
        now: Instant,
    ) -> UsageStats {
        self.emitted_usage = true;
        self.compute_stats(prompt_tokens, completion_tokens, now)
    }

    pub(crate) fn build_live_stats(&self, now: Instant) -> UsageStats {
        self.compute_stats(0, self.observed_deltas, now)
    }

    fn compute_stats(
        &self,
        prompt_tokens: u32,
        completion_tokens: u32,
        now: Instant,
    ) -> UsageStats {
        let total_elapsed = now.saturating_duration_since(self.started_at);
        let elapsed_ms = u64::try_from(total_elapsed.as_millis()).unwrap_or(u64::MAX);

        // Exclude TTFT (prompt prefill + network latency) when decoding spans multiple frames;
        // fall back to total elapsed duration when usage arrives in the same instant as token 1.
        let decode_secs = self
            .first_token_at
            .map(|ft| now.saturating_duration_since(ft).as_secs_f64())
            .unwrap_or(0.0);
        let window_secs = if decode_secs >= 1e-6 {
            decode_secs
        } else {
            total_elapsed.as_secs_f64().max(1e-6)
        };
        let raw_tps = if completion_tokens == 0 {
            0.0
        } else {
            f64::from(completion_tokens) / window_secs
        };

        let ttft_ms = self.first_token_at.map(|ft| {
            u64::try_from(ft.saturating_duration_since(self.started_at).as_millis())
                .unwrap_or(u64::MAX)
        });
        UsageStats {
            prompt_tokens,
            completion_tokens,
            tokens_per_second: if raw_tps.is_finite() { raw_tps } else { 0.0 },
            elapsed_ms,
            ttft_ms,
        }
    }
}

pub(crate) fn resolve_chat_url(base_url: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_owned()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/chat/completions")
    } else {
        format!("{trimmed}/v1/chat/completions")
    }
}

pub(crate) fn resolve_chat_url_for(kind: BackendKind, base_url: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    if kind == BackendKind::Ollama {
        if trimmed.ends_with("/api/chat") || trimmed.ends_with("/chat/completions") {
            return trimmed.to_owned();
        }
        if !trimmed.ends_with("/v1") {
            return format!("{trimmed}/api/chat");
        }
    }
    resolve_chat_url(trimmed)
}

pub(crate) fn resolve_models_url(kind: BackendKind, base_url: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    if kind == BackendKind::Ollama && !trimmed.ends_with("/v1") {
        format!("{trimmed}/api/tags")
    } else if trimmed.ends_with("/models") {
        trimmed.to_owned()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/models")
    } else {
        format!("{trimmed}/v1/models")
    }
}

pub(crate) fn resolve_health_url(kind: BackendKind, base_url: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    match kind {
        BackendKind::LlamaServerLocal => format!("{trimmed}/health"),
        BackendKind::Ollama => format!("{trimmed}/api/tags"),
        BackendKind::OpenAiCompatible => resolve_models_url(kind, trimmed),
    }
}
