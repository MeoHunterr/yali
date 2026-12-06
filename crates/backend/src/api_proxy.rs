use std::io;
use std::sync::{Arc, RwLock};
use std::time::Instant;

use futures::StreamExt;
use reqwest::header::{ACCEPT, ACCEPT_ENCODING, CACHE_CONTROL, CONTENT_TYPE};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use yali_core::{BackendKind, BoxFuture, CancellationToken, CoreError};

use crate::api_http_guard::{
    cors_block, flush_timeout, status_reason, write_all_timeout, write_json_response,
    write_openai_error,
};
use crate::api_proxy_payload::{
    extract_json_tps, record_sse_metrics, sanitize_openai_chat_request, synthesize_json_from_sse,
};
use crate::http_stream::{
    MAX_ERROR_BODY_BYTES, MAX_JSON_BODY_BYTES, read_bounded_bytes_cancellable,
    read_truncated_bytes_cancellable,
};
use crate::llama_process::{LlamaLaunchSpec, LlamaServerManager};
use crate::sse::SseParser;
use crate::wire::{StreamTimingTracker, resolve_chat_url};

pub trait ApiUpstream: Send + Sync {
    fn resolve_model_endpoint<'a>(
        &'a self,
        spec: LlamaLaunchSpec,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<String, CoreError>>;
}

impl ApiUpstream for LlamaServerManager {
    fn resolve_model_endpoint<'a>(
        &'a self,
        spec: LlamaLaunchSpec,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<String, CoreError>> {
        Box::pin(self.ensure_running(spec, cancel))
    }
}

pub(crate) struct SwappableLlamaUpstream {
    pub slot: RwLock<Arc<LlamaServerManager>>,
}

impl ApiUpstream for SwappableLlamaUpstream {
    fn resolve_model_endpoint<'a>(
        &'a self,
        spec: LlamaLaunchSpec,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<String, CoreError>> {
        let mgr = match self.slot.read() {
            Ok(guard) => Arc::clone(&guard),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        };
        Box::pin(async move { mgr.ensure_running(spec, cancel).await })
    }
}

pub(crate) async fn proxy_chat_completions(
    http: &reqwest::Client,
    upstream_base_url: &str,
    raw_body_json: Value,
    enable_cors: bool,
    cancel: &CancellationToken,
    socket: &mut TcpStream,
) -> io::Result<(u16, Option<f64>)> {
    let chat_url = resolve_chat_url(upstream_base_url);
    let mut body_json = sanitize_openai_chat_request(raw_body_json);
    if body_json.get("stream").and_then(Value::as_bool) == Some(true) {
        proxy_streaming_chat(http, &chat_url, &mut body_json, enable_cors, cancel, socket).await
    } else {
        proxy_non_streaming_chat(http, &chat_url, &mut body_json, enable_cors, cancel, socket).await
    }
}

async fn send_upstream_chat(
    http: &reqwest::Client,
    chat_url: &str,
    body_json: &Value,
    accept_sse: bool,
    enable_cors: bool,
    cancel: &CancellationToken,
    socket: &mut TcpStream,
) -> io::Result<Result<reqwest::Response, u16>> {
    let mut builder = http.post(chat_url).json(body_json);
    if accept_sse {
        builder = builder
            .header(ACCEPT, "text/event-stream")
            .header(ACCEPT_ENCODING, "identity")
            .header(CACHE_CONTROL, "no-cache");
    }
    let send_res = tokio::select! {
        biased;
        () = cancel.cancelled() => {
            let st = write_openai_error(socket, 503, "Service Unavailable", "server_error", "server shutting down", enable_cors).await?;
            return Ok(Err(st));
        }
        res = builder.send() => res,
    };
    match send_res {
        Ok(resp) => Ok(Ok(resp)),
        Err(err) => {
            let st = write_openai_error(
                socket,
                502,
                "Bad Gateway",
                "upstream_error",
                &format!("upstream request failed: {err}"),
                enable_cors,
            )
            .await?;
            Ok(Err(st))
        }
    }
}

async fn proxy_streaming_chat(
    http: &reqwest::Client,
    chat_url: &str,
    body_json: &mut Value,
    enable_cors: bool,
    cancel: &CancellationToken,
    socket: &mut TcpStream,
) -> io::Result<(u16, Option<f64>)> {
    if let Some(obj) = body_json.as_object_mut() {
        obj.insert("stream".to_owned(), Value::Bool(true));
        obj.entry("stream_options".to_owned())
            .or_insert_with(|| json!({"include_usage": true}));
    }
    let started_at = Instant::now();
    let resp =
        match send_upstream_chat(http, chat_url, body_json, true, enable_cors, cancel, socket)
            .await?
        {
            Ok(r) => r,
            Err(st) => return Ok((st, None)),
        };
    if !resp.status().is_success() {
        return forward_upstream_error(resp, enable_cors, cancel, socket).await;
    }

    let cors = cors_block(enable_cors);
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n{cors}Connection: close\r\n\r\n"
    );
    write_all_timeout(socket, head.as_bytes()).await?;
    flush_timeout(socket).await?;

    let tps = pump_sse_proxy(resp, started_at, cancel, socket).await?;
    Ok((200, tps))
}

async fn pump_sse_proxy(
    resp: reqwest::Response,
    started_at: Instant,
    cancel: &CancellationToken,
    socket: &mut TcpStream,
) -> io::Result<Option<f64>> {
    let mut byte_stream = resp.bytes_stream();
    let mut parser = SseParser::new();
    let mut tracker = StreamTimingTracker::new(started_at);
    let mut measured_tps: Option<f64> = None;

    loop {
        let next_chunk = tokio::select! {
            biased;
            () = cancel.cancelled() => break,
            chunk = byte_stream.next() => chunk,
        };
        let Some(Ok(bytes)) = next_chunk else {
            if let Ok(trailing) = parser.finish() {
                record_sse_metrics(&trailing, &mut tracker, &mut measured_tps);
            }
            break;
        };
        if let Ok(items) = parser.push_bytes(&bytes) {
            record_sse_metrics(&items, &mut tracker, &mut measured_tps);
        }
        if write_all_timeout(socket, &bytes).await.is_err() || flush_timeout(socket).await.is_err()
        {
            break;
        }
    }

    if measured_tps.is_none() && tracker.observed_deltas > 0 {
        let stats = tracker.build_stats(0, tracker.observed_deltas, Instant::now());
        if stats.tokens_per_second > 0.0 {
            measured_tps = Some(stats.tokens_per_second);
        }
    }
    Ok(measured_tps)
}

async fn proxy_non_streaming_chat(
    http: &reqwest::Client,
    chat_url: &str,
    body_json: &mut Value,
    enable_cors: bool,
    cancel: &CancellationToken,
    socket: &mut TcpStream,
) -> io::Result<(u16, Option<f64>)> {
    if let Some(obj) = body_json.as_object_mut() {
        obj.insert("stream".to_owned(), Value::Bool(false));
    }
    let started_at = Instant::now();
    let resp = match send_upstream_chat(
        http,
        chat_url,
        body_json,
        false,
        enable_cors,
        cancel,
        socket,
    )
    .await?
    {
        Ok(r) => r,
        Err(st) => return Ok((st, None)),
    };
    if !resp.status().is_success() {
        return forward_upstream_error(resp, enable_cors, cancel, socket).await;
    }

    let is_sse = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/event-stream"));
    let raw_bytes = match read_upstream_body_or_reply(resp, enable_cors, cancel, socket).await? {
        Ok(bytes) => bytes,
        Err(st) => return Ok((st, None)),
    };
    let elapsed_secs = started_at.elapsed().as_secs_f64().max(1e-6);
    let model_id = body_json
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("local");

    let (json_text, tps) = if is_sse || raw_bytes.starts_with(b"data:") {
        synthesize_json_from_sse(&raw_bytes, model_id, started_at)
    } else {
        let text = String::from_utf8_lossy(&raw_bytes).into_owned();
        let tps = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|val| extract_json_tps(&val, elapsed_secs));
        (text, tps)
    };

    write_json_response(socket, 200, "OK", &json_text, enable_cors).await?;
    Ok((200, tps))
}

async fn read_upstream_body_or_reply(
    resp: reqwest::Response,
    enable_cors: bool,
    cancel: &CancellationToken,
    socket: &mut TcpStream,
) -> io::Result<Result<Vec<u8>, u16>> {
    match read_bounded_bytes_cancellable(
        BackendKind::LlamaServerLocal,
        resp,
        MAX_JSON_BODY_BYTES,
        cancel,
    )
    .await
    {
        Ok(bytes) => Ok(Ok(bytes)),
        Err(CoreError::Cancelled) => {
            let st = write_openai_error(
                socket,
                503,
                "Service Unavailable",
                "server_error",
                "server shutting down",
                enable_cors,
            )
            .await?;
            Ok(Err(st))
        }
        Err(err) => {
            let st = write_openai_error(
                socket,
                502,
                "Bad Gateway",
                "upstream_error",
                &err.to_string(),
                enable_cors,
            )
            .await?;
            Ok(Err(st))
        }
    }
}

async fn forward_upstream_error(
    resp: reqwest::Response,
    enable_cors: bool,
    cancel: &CancellationToken,
    socket: &mut TcpStream,
) -> io::Result<(u16, Option<f64>)> {
    let status = resp.status().as_u16();
    let raw = match read_truncated_bytes_cancellable(resp, MAX_ERROR_BODY_BYTES, cancel).await {
        Ok(bytes) => bytes,
        Err(_) => {
            let st = write_openai_error(
                socket,
                503,
                "Service Unavailable",
                "server_error",
                "server shutting down",
                enable_cors,
            )
            .await?;
            return Ok((st, None));
        }
    };
    let body = String::from_utf8_lossy(&raw);
    if body.trim_start().starts_with('{') && serde_json::from_str::<Value>(&body).is_ok() {
        write_json_response(socket, status, status_reason(status), &body, enable_cors).await?;
    } else {
        write_openai_error(
            socket,
            status,
            status_reason(status),
            "upstream_error",
            body.trim(),
            enable_cors,
        )
        .await?;
    }
    Ok((status, None))
}
