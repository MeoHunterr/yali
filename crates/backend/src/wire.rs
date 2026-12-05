use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use yali_core::{
    BackendKind, BoxFuture, CancellationToken, CoreError, EventSink, InferenceRequest,
    ModelDescriptor, Role, StreamEvent, UsageStats,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointConfig {
    pub base_url: String,
    pub api_key: Option<String>,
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

        UsageStats {
            prompt_tokens,
            completion_tokens,
            tokens_per_second: if raw_tps.is_finite() { raw_tps } else { 0.0 },
            elapsed_ms,
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct WireChatRequest<'a> {
    pub model: &'a str,
    pub messages: Vec<WireMessage<'a>>,
    pub temperature: f32,
    pub top_p: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    pub stream: bool,
    pub stream_options: WireStreamOptions,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<WireOllamaOptions>,
}

#[derive(Debug, Serialize)]
pub(crate) struct WireMessage<'a> {
    pub role: &'static str,
    pub content: &'a str,
}

#[derive(Debug, Serialize)]
pub(crate) struct WireStreamOptions {
    pub include_usage: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct WireOllamaOptions {
    pub num_ctx: u32,
}

impl<'a> WireChatRequest<'a> {
    pub(crate) fn from_request(kind: BackendKind, req: &'a InferenceRequest) -> Self {
        let mut messages = Vec::with_capacity(req.messages.len() + 1);
        if let Some(sys) = req.params.system_prompt.as_deref()
            && !sys.trim().is_empty()
        {
            let already_prefixed = req
                .messages
                .first()
                .is_some_and(|m| m.role == Role::System && m.content == sys);
            if !already_prefixed {
                messages.push(WireMessage {
                    role: "system",
                    content: sys,
                });
            }
        }
        for msg in &req.messages {
            let role = match msg.role {
                Role::System => "system",
                Role::User => "user",
                Role::Assistant => "assistant",
            };
            messages.push(WireMessage {
                role,
                content: &msg.content,
            });
        }

        Self {
            model: &req.model.id,
            messages,
            temperature: req.params.temperature,
            top_p: req.params.top_p,
            max_tokens: req.params.max_tokens,
            stream: true,
            stream_options: WireStreamOptions {
                include_usage: true,
            },
            options: (kind == BackendKind::Ollama).then_some(WireOllamaOptions {
                num_ctx: req.params.context_length,
            }),
        }
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct WireModelsPayload {
    #[serde(default)]
    pub data: Vec<WireOpenAiModel>,
    #[serde(default)]
    pub models: Vec<WireOllamaModel>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct WireOpenAiModel {
    pub id: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct WireOllamaModel {
    pub name: String,
}

impl WireModelsPayload {
    pub(crate) fn into_descriptors(
        self,
        kind: BackendKind,
        base_url: &str,
    ) -> Vec<ModelDescriptor> {
        let mut out = Vec::new();
        for item in self.models {
            if !item.name.trim().is_empty() {
                let reasoning = looks_like_reasoning_model(&item.name);
                out.push(ModelDescriptor {
                    id: item.name.clone(),
                    display_name: item.name,
                    backend: kind,
                    location: base_url.to_owned(),
                    gguf: None,
                    supports_reasoning: reasoning,
                });
            }
        }
        for item in self.data {
            if !item.id.trim().is_empty() {
                let reasoning = looks_like_reasoning_model(&item.id);
                out.push(ModelDescriptor {
                    id: item.id.clone(),
                    display_name: item.id,
                    backend: kind,
                    location: base_url.to_owned(),
                    gguf: None,
                    supports_reasoning: reasoning,
                });
            }
        }
        out
    }
}

fn looks_like_reasoning_model(model_id: &str) -> bool {
    let lower = model_id.to_ascii_lowercase();
    lower.contains("deepseek-r1")
        || lower.contains("qwq")
        || lower.contains("thinking")
        || lower.contains("reasoner")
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
