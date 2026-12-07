use std::time::{Duration, Instant};

use reqwest::header::{ACCEPT, ACCEPT_ENCODING, CACHE_CONTROL};
use tokio::sync::mpsc;
use yali_core::{
    BackendKind, CoreError, EventSink, InferenceRequest, ModelDescriptor, StreamEvent,
};

use crate::endpoint_guard::ensure_bearer_transport_safe;
use crate::http_stream::{
    MAX_ERROR_BODY_BYTES, MAX_JSON_BODY_BYTES, SseStreamContext, format_http_status_error,
    map_reqwest_err, pump_sse_stream, read_bounded_bytes, read_error_response,
    read_truncated_bytes,
};
pub use crate::wire::{CancelSignal, EndpointConfig, MpscEventSink, bounded_event_channel};
use crate::wire::{resolve_chat_url_for, resolve_health_url, resolve_models_url};
use crate::wire_payload::{WireChatRequest, WireModelsPayload};

const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const METADATA_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
pub struct HttpStreamClient {
    client: reqwest::Client,
}

impl HttpStreamClient {
    pub fn new() -> Result<Self, CoreError> {
        let client = reqwest::Client::builder()
            .connect_timeout(DEFAULT_CONNECT_TIMEOUT)
            .tcp_nodelay(true)
            .build()
            .map_err(|err| CoreError::Backend {
                kind: BackendKind::OpenAiCompatible,
                message: format!("failed to build HTTP client: {err}"),
            })?;
        Ok(Self { client })
    }

    pub fn with_reqwest(client: reqwest::Client) -> Self {
        Self { client }
    }

    pub fn reqwest_client(&self) -> &reqwest::Client {
        &self.client
    }

    pub async fn check_health(
        &self,
        kind: BackendKind,
        endpoint: &EndpointConfig,
    ) -> Result<(), CoreError> {
        if endpoint.base_url.trim().is_empty() {
            return Err(CoreError::Validation(
                "endpoint base_url must not be empty".to_owned(),
            ));
        }
        let url = resolve_health_url(kind, &endpoint.base_url);
        ensure_bearer_transport_safe(&url, endpoint.api_key.as_deref())?;
        let mut req = self.client.get(url).timeout(METADATA_REQUEST_TIMEOUT);
        if let Some(key) = &endpoint.api_key {
            req = req.bearer_auth(key);
        }
        let resp = req.send().await.map_err(|err| map_reqwest_err(kind, err))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = read_truncated_bytes(resp, MAX_ERROR_BODY_BYTES).await;
            return Err(format_http_status_error(kind, status, &body));
        }
        Ok(())
    }

    pub async fn list_models(
        &self,
        kind: BackendKind,
        endpoint: &EndpointConfig,
    ) -> Result<Vec<ModelDescriptor>, CoreError> {
        if endpoint.base_url.trim().is_empty() {
            return Err(CoreError::Validation(
                "endpoint base_url must not be empty".to_owned(),
            ));
        }
        let url = resolve_models_url(kind, &endpoint.base_url);
        ensure_bearer_transport_safe(&url, endpoint.api_key.as_deref())?;
        let mut req = self.client.get(url).timeout(METADATA_REQUEST_TIMEOUT);
        if let Some(key) = &endpoint.api_key {
            req = req.bearer_auth(key);
        }
        let resp = req.send().await.map_err(|err| map_reqwest_err(kind, err))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = read_truncated_bytes(resp, MAX_ERROR_BODY_BYTES).await;
            return Err(format_http_status_error(kind, status, &body));
        }
        let raw = read_bounded_bytes(kind, resp, MAX_JSON_BODY_BYTES).await?;
        let parsed: WireModelsPayload = serde_json::from_slice(&raw)
            .map_err(|err| CoreError::Serialization(format!("invalid models response: {err}")))?;
        Ok(parsed.into_descriptors(kind, &endpoint.base_url))
    }

    pub async fn stream_chat_mpsc(
        &self,
        kind: BackendKind,
        endpoint: &EndpointConfig,
        request: InferenceRequest,
        sender: mpsc::Sender<StreamEvent>,
        stop: impl Into<CancelSignal>,
    ) -> Result<(), CoreError> {
        let sink = MpscEventSink::new(sender);
        self.stream_chat(kind, endpoint, request, &sink, stop.into())
            .await
    }

    pub async fn stream_chat(
        &self,
        kind: BackendKind,
        endpoint: &EndpointConfig,
        request: InferenceRequest,
        sink: &dyn EventSink,
        mut stop: CancelSignal,
    ) -> Result<(), CoreError> {
        let request_id = request.request_id;
        match self
            .run_stream(kind, endpoint, request, sink, &mut stop)
            .await
        {
            Ok(()) => Ok(()),
            Err(CoreError::Cancelled) => {
                let _ = sink.send(StreamEvent::Cancelled { request_id }).await;
                Err(CoreError::Cancelled)
            }
            Err(CoreError::ChannelClosed) => Err(CoreError::ChannelClosed),
            Err(err) => {
                let _ = sink
                    .send(StreamEvent::Failed {
                        request_id,
                        error: err.clone(),
                    })
                    .await;
                Err(err)
            }
        }
    }

    async fn run_stream(
        &self,
        kind: BackendKind,
        endpoint: &EndpointConfig,
        request: InferenceRequest,
        sink: &dyn EventSink,
        stop: &mut CancelSignal,
    ) -> Result<(), CoreError> {
        request.validate()?;
        if endpoint.base_url.trim().is_empty() {
            return Err(CoreError::Validation(
                "endpoint base_url must not be empty".to_owned(),
            ));
        }
        if stop.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let started_at = Instant::now();
        let response = self
            .open_sse_response(kind, endpoint, &request, stop)
            .await?;
        pump_sse_stream(
            SseStreamContext {
                kind,
                request_id: request.request_id,
                thinking_enabled: request.params.thinking_enabled,
                started_at,
            },
            response,
            sink,
            stop,
        )
        .await
    }

    async fn open_sse_response(
        &self,
        kind: BackendKind,
        endpoint: &EndpointConfig,
        request: &InferenceRequest,
        stop: &mut CancelSignal,
    ) -> Result<reqwest::Response, CoreError> {
        let url = resolve_chat_url_for(kind, &endpoint.base_url);
        ensure_bearer_transport_safe(&url, endpoint.api_key.as_deref())?;
        let body = WireChatRequest::from_request(kind, request);
        let accept = if url.ends_with("/api/chat") {
            "application/x-ndjson"
        } else {
            "text/event-stream"
        };

        let mut builder = self
            .client
            .post(url)
            .header(ACCEPT, accept)
            // Disable gzip negotiation so SSE frames stream unbuffered instead of waiting for deflate blocks.
            .header(ACCEPT_ENCODING, "identity")
            .header(CACHE_CONTROL, "no-cache")
            .json(&body);
        if let Some(key) = &endpoint.api_key {
            builder = builder.bearer_auth(key);
        }

        let response = tokio::select! {
            biased;
            () = stop.cancelled() => return Err(CoreError::Cancelled),
            res = builder.send() => res.map_err(|err| map_reqwest_err(kind, err))?,
        };

        if !response.status().is_success() {
            return Err(read_error_response(kind, response, stop).await);
        }
        Ok(response)
    }
}
