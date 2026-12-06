use std::time::{Duration, Instant};

use futures::StreamExt;
use reqwest::header::{ACCEPT, ACCEPT_ENCODING, CACHE_CONTROL};
use tokio::sync::mpsc;
use yali_core::{
    BackendKind, CoreError, EventSink, InferenceRequest, ModelDescriptor, RequestId, StreamEvent,
};

use crate::sse::{ParsedSseItem, SseError, SseParser, extract_error_message};
pub use crate::wire::{CancelSignal, EndpointConfig, MpscEventSink, bounded_event_channel};
use crate::wire::{StreamTimingTracker, resolve_chat_url, resolve_health_url, resolve_models_url};
use crate::wire_payload::{WireChatRequest, WireModelsPayload};

const MAX_ERROR_BODY_BYTES: usize = 16 * 1024;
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
        let mut req = self.client.get(url).timeout(METADATA_REQUEST_TIMEOUT);
        if let Some(key) = &endpoint.api_key {
            req = req.bearer_auth(key);
        }
        let resp = req.send().await.map_err(|err| map_reqwest_err(kind, err))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            let detail = extract_error_message(&body);
            let msg = if detail.is_empty() {
                format!("HTTP {status}")
            } else {
                format!("HTTP {status}: {detail}")
            };
            return Err(CoreError::Backend { kind, message: msg });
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
        let mut req = self.client.get(url).timeout(METADATA_REQUEST_TIMEOUT);
        if let Some(key) = &endpoint.api_key {
            req = req.bearer_auth(key);
        }
        let resp = req.send().await.map_err(|err| map_reqwest_err(kind, err))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            let detail = extract_error_message(&body);
            let msg = if detail.is_empty() {
                format!("HTTP {status}")
            } else {
                format!("HTTP {status}: {detail}")
            };
            return Err(CoreError::Backend { kind, message: msg });
        }
        let raw = resp
            .text()
            .await
            .map_err(|err| map_reqwest_err(kind, err))?;
        let parsed: WireModelsPayload = serde_json::from_str(&raw)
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
        self.pump_sse_stream(kind, request.request_id, started_at, response, sink, stop)
            .await
    }

    async fn open_sse_response(
        &self,
        kind: BackendKind,
        endpoint: &EndpointConfig,
        request: &InferenceRequest,
        stop: &mut CancelSignal,
    ) -> Result<reqwest::Response, CoreError> {
        let url = resolve_chat_url(&endpoint.base_url);
        let body = WireChatRequest::from_request(kind, request);

        let mut builder = self
            .client
            .post(url)
            .header(ACCEPT, "text/event-stream")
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

    async fn pump_sse_stream(
        &self,
        kind: BackendKind,
        request_id: RequestId,
        started_at: Instant,
        response: reqwest::Response,
        sink: &dyn EventSink,
        stop: &mut CancelSignal,
    ) -> Result<(), CoreError> {
        let mut byte_stream = response.bytes_stream();
        let mut parser = SseParser::new();
        let mut tracker = StreamTimingTracker::new(started_at);

        while !parser.is_done() {
            // Poll cancellation first so buffered socket data never delays an explicit Stop action.
            let next_chunk = tokio::select! {
                biased;
                () = stop.cancelled() => return Err(CoreError::Cancelled),
                chunk = byte_stream.next() => chunk,
            };

            let Some(chunk_res) = next_chunk else {
                let trailing = parser.finish().map_err(|err| map_sse_err(kind, err))?;
                emit_items(request_id, trailing, &mut tracker, sink, stop).await?;
                break;
            };

            let bytes = chunk_res.map_err(|err| map_reqwest_err(kind, err))?;
            let items = parser
                .push_bytes(&bytes)
                .map_err(|err| map_sse_err(kind, err))?;
            if emit_items(request_id, items, &mut tracker, sink, stop).await? {
                break;
            }
        }

        if !tracker.emitted_usage && tracker.observed_deltas > 0 {
            let stats = tracker.build_stats(0, tracker.observed_deltas, Instant::now());
            send_cancellable(sink, StreamEvent::UsageStats { request_id, stats }, stop).await?;
        }

        send_cancellable(
            sink,
            StreamEvent::Completed {
                request_id,
                finish_reason: tracker.finish_reason,
            },
            stop,
        )
        .await
    }
}

async fn emit_items(
    request_id: RequestId,
    items: Vec<ParsedSseItem>,
    tracker: &mut StreamTimingTracker,
    sink: &dyn EventSink,
    stop: &mut CancelSignal,
) -> Result<bool, CoreError> {
    for item in items {
        match item {
            ParsedSseItem::ReasoningDelta(delta) => {
                let now = Instant::now();
                tracker.record_delta(now);
                send_cancellable(
                    sink,
                    StreamEvent::ReasoningDelta { request_id, delta },
                    stop,
                )
                .await?;
                maybe_emit_periodic_usage(request_id, tracker, now, sink, stop).await?;
            }
            ParsedSseItem::ContentDelta(delta) => {
                let now = Instant::now();
                tracker.record_delta(now);
                send_cancellable(sink, StreamEvent::TokenDelta { request_id, delta }, stop).await?;
                maybe_emit_periodic_usage(request_id, tracker, now, sink, stop).await?;
            }
            ParsedSseItem::Usage(usage) => {
                let stats = tracker.build_stats(
                    usage.prompt_tokens,
                    usage.completion_tokens,
                    Instant::now(),
                );
                send_cancellable(sink, StreamEvent::UsageStats { request_id, stats }, stop).await?;
            }
            ParsedSseItem::FinishReason(reason) => {
                tracker.finish_reason = Some(reason);
            }
            ParsedSseItem::Done => return Ok(true),
        }
    }
    Ok(false)
}

async fn maybe_emit_periodic_usage(
    request_id: RequestId,
    tracker: &StreamTimingTracker,
    now: Instant,
    sink: &dyn EventSink,
    stop: &mut CancelSignal,
) -> Result<(), CoreError> {
    if !tracker.emitted_usage && tracker.observed_deltas.is_multiple_of(16) {
        let stats = tracker.build_live_stats(now);
        send_cancellable(sink, StreamEvent::UsageStats { request_id, stats }, stop).await?;
    }
    Ok(())
}

async fn send_cancellable(
    sink: &dyn EventSink,
    event: StreamEvent,
    stop: &mut CancelSignal,
) -> Result<(), CoreError> {
    tokio::select! {
        biased;
        () = stop.cancelled() => Err(CoreError::Cancelled),
        res = sink.send(event) => res,
    }
}

async fn read_error_response(
    kind: BackendKind,
    response: reqwest::Response,
    stop: &mut CancelSignal,
) -> CoreError {
    let status = response.status();
    let mut stream = response.bytes_stream();
    let mut collected = Vec::new();

    while collected.len() < MAX_ERROR_BODY_BYTES {
        let next = tokio::select! {
            biased;
            () = stop.cancelled() => return CoreError::Cancelled,
            chunk = stream.next() => chunk,
        };
        match next {
            Some(Ok(bytes)) => {
                let remaining = MAX_ERROR_BODY_BYTES.saturating_sub(collected.len());
                collected.extend_from_slice(&bytes[..bytes.len().min(remaining)]);
            }
            Some(Err(_)) | None => break,
        }
    }

    let raw_body = String::from_utf8_lossy(&collected);
    let detail = extract_error_message(&raw_body);
    let message = if detail.is_empty() {
        format!("HTTP {status}")
    } else {
        format!("HTTP {status}: {detail}")
    };
    CoreError::Backend { kind, message }
}

fn map_reqwest_err(kind: BackendKind, err: reqwest::Error) -> CoreError {
    if err.is_timeout() {
        CoreError::Timeout(format!("{kind} HTTP timeout: {err}"))
    } else {
        CoreError::Backend {
            kind,
            message: err.to_string(),
        }
    }
}

fn map_sse_err(kind: BackendKind, err: SseError) -> CoreError {
    match err {
        SseError::UpstreamError(message) => CoreError::Backend { kind, message },
        SseError::InvalidUtf8(_)
        | SseError::InvalidJson { .. }
        | SseError::BufferLimitExceeded(_) => CoreError::Serialization(err.to_string()),
    }
}
