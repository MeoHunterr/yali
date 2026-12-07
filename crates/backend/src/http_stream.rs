use std::time::Instant;

use futures::StreamExt;
use yali_core::{BackendKind, CancellationToken, CoreError, EventSink, RequestId, StreamEvent};

use crate::sse::{ParsedSseItem, SseError, SseParser, extract_error_message};
use crate::wire::{CancelSignal, StreamTimingTracker};

pub(crate) const MAX_JSON_BODY_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAX_ERROR_BODY_BYTES: usize = 16 * 1024;

pub(crate) async fn read_bounded_bytes(
    kind: BackendKind,
    response: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, CoreError> {
    if let Some(len) = response.content_length()
        && len > max_bytes as u64
    {
        return Err(CoreError::Serialization(format!(
            "HTTP response exceeded {max_bytes} byte safety limit"
        )));
    }
    let mut stream = response.bytes_stream();
    let mut out = Vec::new();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|err| map_reqwest_err(kind, err))?;
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(CoreError::Serialization(format!(
                "HTTP response exceeded {max_bytes} byte safety limit"
            )));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

pub(crate) async fn read_bounded_bytes_cancellable(
    kind: BackendKind,
    response: reqwest::Response,
    max_bytes: usize,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, CoreError> {
    if let Some(len) = response.content_length()
        && len > max_bytes as u64
    {
        return Err(CoreError::Serialization(format!(
            "HTTP response exceeded {max_bytes} byte safety limit"
        )));
    }
    let mut stream = response.bytes_stream();
    let mut out = Vec::new();
    loop {
        let next = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(CoreError::Cancelled),
            chunk = stream.next() => chunk,
        };
        let Some(chunk_res) = next else {
            return Ok(out);
        };
        let chunk = chunk_res.map_err(|err| map_reqwest_err(kind, err))?;
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(CoreError::Serialization(format!(
                "HTTP response exceeded {max_bytes} byte safety limit"
            )));
        }
        out.extend_from_slice(&chunk);
    }
}

pub(crate) async fn read_truncated_bytes(response: reqwest::Response, max_bytes: usize) -> Vec<u8> {
    let mut stream = response.bytes_stream();
    let mut collected = Vec::new();
    while collected.len() < max_bytes {
        match stream.next().await {
            Some(Ok(bytes)) => {
                let remaining = max_bytes.saturating_sub(collected.len());
                collected.extend_from_slice(&bytes[..bytes.len().min(remaining)]);
            }
            Some(Err(_)) | None => break,
        }
    }
    collected
}

pub(crate) async fn read_truncated_bytes_cancellable(
    response: reqwest::Response,
    max_bytes: usize,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, CoreError> {
    let mut stream = response.bytes_stream();
    let mut collected = Vec::new();
    while collected.len() < max_bytes {
        let next = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(CoreError::Cancelled),
            chunk = stream.next() => chunk,
        };
        match next {
            Some(Ok(bytes)) => {
                let remaining = max_bytes.saturating_sub(collected.len());
                collected.extend_from_slice(&bytes[..bytes.len().min(remaining)]);
            }
            Some(Err(_)) | None => break,
        }
    }
    Ok(collected)
}

pub(crate) struct SseStreamContext {
    pub kind: BackendKind,
    pub request_id: RequestId,
    pub thinking_enabled: bool,
    pub started_at: Instant,
}

pub(crate) async fn pump_sse_stream(
    ctx: SseStreamContext,
    response: reqwest::Response,
    sink: &dyn EventSink,
    stop: &mut CancelSignal,
) -> Result<(), CoreError> {
    let mut byte_stream = response.bytes_stream();
    let mut parser = SseParser::with_thinking(ctx.thinking_enabled);
    let mut tracker = StreamTimingTracker::new(ctx.started_at);

    while !parser.is_done() {
        // Poll cancellation first so buffered socket data never delays an explicit Stop action.
        let next_chunk = tokio::select! {
            biased;
            () = stop.cancelled() => return Err(CoreError::Cancelled),
            chunk = byte_stream.next() => chunk,
        };

        let Some(chunk_res) = next_chunk else {
            let trailing = parser.finish().map_err(|err| map_sse_err(ctx.kind, err))?;
            emit_items(ctx.request_id, trailing, &mut tracker, sink, stop).await?;
            break;
        };

        let bytes = chunk_res.map_err(|err| map_reqwest_err(ctx.kind, err))?;
        let items = parser
            .push_bytes(&bytes)
            .map_err(|err| map_sse_err(ctx.kind, err))?;
        if emit_items(ctx.request_id, items, &mut tracker, sink, stop).await? {
            break;
        }
    }

    if !tracker.emitted_usage && tracker.observed_deltas > 0 {
        let stats = tracker.build_stats(0, tracker.observed_deltas, Instant::now());
        send_cancellable(
            sink,
            StreamEvent::UsageStats {
                request_id: ctx.request_id,
                stats,
            },
            stop,
        )
        .await?;
    }

    send_cancellable(
        sink,
        StreamEvent::Completed {
            request_id: ctx.request_id,
            finish_reason: tracker.finish_reason,
        },
        stop,
    )
    .await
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

pub(crate) async fn read_error_response(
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

    format_http_status_error(kind, status, &collected)
}

pub(crate) fn format_http_status_error(
    kind: BackendKind,
    status: reqwest::StatusCode,
    raw_bytes: &[u8],
) -> CoreError {
    let raw_body = String::from_utf8_lossy(raw_bytes);
    let detail = extract_error_message(&raw_body);
    let message = if detail.is_empty() {
        format!("HTTP {status}")
    } else {
        format!("HTTP {status}: {detail}")
    };
    CoreError::Backend { kind, message }
}

pub(crate) fn map_reqwest_err(kind: BackendKind, err: reqwest::Error) -> CoreError {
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
