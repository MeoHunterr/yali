use std::io;
use std::sync::{Arc, RwLock};
use std::time::Instant;

use futures::StreamExt;
use reqwest::header::{ACCEPT, ACCEPT_ENCODING, CACHE_CONTROL, CONTENT_TYPE};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use yali_core::{BoxFuture, CancellationToken, CoreError};

use crate::api_http::{cors_block, status_reason, write_json_response, write_openai_error};
use crate::llama_process::{LlamaLaunchSpec, LlamaServerManager};
use crate::sse::{ParsedSseItem, SseParser};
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
    mut body_json: Value,
    enable_cors: bool,
    cancel: &CancellationToken,
    socket: &mut TcpStream,
) -> io::Result<(u16, Option<f64>)> {
    let chat_url = resolve_chat_url(upstream_base_url);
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
        return forward_upstream_error(resp, enable_cors, socket).await;
    }

    let cors = cors_block(enable_cors);
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n{cors}Connection: close\r\n\r\n"
    );
    socket.write_all(head.as_bytes()).await?;
    socket.flush().await?;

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
        if socket.write_all(&bytes).await.is_err() || socket.flush().await.is_err() {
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

fn record_sse_metrics(
    items: &[ParsedSseItem],
    tracker: &mut StreamTimingTracker,
    measured_tps: &mut Option<f64>,
) {
    let now = Instant::now();
    for item in items {
        match item {
            ParsedSseItem::ReasoningDelta(_) | ParsedSseItem::ContentDelta(_) => {
                tracker.record_delta(now);
            }
            ParsedSseItem::Usage(u) => {
                let stats = tracker.build_stats(u.prompt_tokens, u.completion_tokens, now);
                if stats.tokens_per_second > 0.0 {
                    *measured_tps = Some(stats.tokens_per_second);
                }
            }
            ParsedSseItem::FinishReason(_) | ParsedSseItem::Done => {}
        }
    }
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
        return forward_upstream_error(resp, enable_cors, socket).await;
    }

    let is_sse = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/event-stream"));
    let raw_bytes = resp.bytes().await.unwrap_or_default();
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

fn extract_json_tps(val: &Value, elapsed_secs: f64) -> Option<f64> {
    if let Some(native_tps) = val
        .get("timings")
        .and_then(|t| t.get("predicted_per_second"))
        .and_then(Value::as_f64)
        .filter(|&v| v.is_finite() && v > 0.0)
    {
        return Some(native_tps);
    }
    let completion_tokens = val
        .get("usage")
        .and_then(|u| u.get("completion_tokens"))
        .and_then(Value::as_u64)?;
    if completion_tokens == 0 {
        return None;
    }
    let computed = (completion_tokens as f64) / elapsed_secs;
    computed.is_finite().then_some(computed)
}

fn synthesize_json_from_sse(
    raw_sse: &[u8],
    model_id: &str,
    started_at: Instant,
) -> (String, Option<f64>) {
    let (content, reasoning, finish_reason, prompt_tokens, completion_tokens, measured_tps) =
        collect_sse_completion(raw_sse, started_at);
    let mut message = json!({ "role": "assistant", "content": content });
    if !reasoning.is_empty()
        && let Some(obj) = message.as_object_mut()
    {
        obj.insert("reasoning_content".to_owned(), Value::String(reasoning));
    }
    let payload = json!({
        "id": "chatcmpl-yali",
        "object": "chat.completion",
        "model": model_id,
        "choices": [{
            "index": 0,
            "message": message,
            "finish_reason": finish_reason,
        }],
        "usage": {
            "prompt_tokens": prompt_tokens,
            "completion_tokens": completion_tokens,
            "total_tokens": prompt_tokens.saturating_add(completion_tokens),
        }
    });
    (payload.to_string(), measured_tps)
}

fn collect_sse_completion(
    raw_sse: &[u8],
    started_at: Instant,
) -> (String, String, String, u32, u32, Option<f64>) {
    let mut parser = SseParser::new();
    let mut tracker = StreamTimingTracker::new(started_at);
    let mut content = String::new();
    let mut reasoning = String::new();
    let mut finish_reason = "stop".to_owned();
    let (mut prompt_tokens, mut completion_tokens, mut tps) = (0_u32, 0_u32, None);

    let mut items = parser.push_bytes(raw_sse).unwrap_or_default();
    if let Ok(mut tail) = parser.finish() {
        items.append(&mut tail);
    }
    let now = Instant::now();
    for item in items {
        match item {
            ParsedSseItem::ContentDelta(d) => {
                tracker.record_delta(now);
                content.push_str(&d);
            }
            ParsedSseItem::ReasoningDelta(d) => {
                tracker.record_delta(now);
                reasoning.push_str(&d);
            }
            ParsedSseItem::FinishReason(r) => finish_reason = r,
            ParsedSseItem::Usage(u) => {
                prompt_tokens = u.prompt_tokens;
                completion_tokens = u.completion_tokens;
                let st = tracker.build_stats(prompt_tokens, completion_tokens, now);
                tps = (st.tokens_per_second > 0.0).then_some(st.tokens_per_second);
            }
            ParsedSseItem::Done => {}
        }
    }
    if completion_tokens == 0 {
        completion_tokens = tracker.observed_deltas;
    }
    if tps.is_none() && completion_tokens > 0 {
        let st = tracker.build_stats(prompt_tokens, completion_tokens, now);
        tps = (st.tokens_per_second > 0.0).then_some(st.tokens_per_second);
    }
    (
        content,
        reasoning,
        finish_reason,
        prompt_tokens,
        completion_tokens,
        tps,
    )
}

async fn forward_upstream_error(
    resp: reqwest::Response,
    enable_cors: bool,
    socket: &mut TcpStream,
) -> io::Result<(u16, Option<f64>)> {
    let status = resp.status().as_u16();
    let body = resp.text().await.unwrap_or_default();
    if body.trim_start().starts_with('{') {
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
