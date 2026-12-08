use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use yali_core::{ApiRequestLog, CoreError};

use crate::api_http::{HttpReadError, PendingHttpRequest, read_http_body, read_http_headers};
use crate::api_http_guard::{
    build_gguf_launch_spec, check_bearer_auth, format_gguf_models_json, parse_chat_body,
    status_reason, validate_host_header, validate_json_content_type, validate_origin_header,
    write_cors_preflight, write_json_response, write_openai_error,
};
use crate::api_proxy::{ProxyUpstream, proxy_chat_completions};
use crate::api_server::ServerContext;
use crate::llama_process::{BUSY_LEASE_ERR_PREFIX, UpstreamLease};

const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(30);
const BODY_READ_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) async fn handle_connection(mut socket: TcpStream, ctx: Arc<ServerContext>) {
    let _ = socket.set_nodelay(true);
    let Some(pending) = read_and_guard_headers(&mut socket, &ctx).await else {
        return;
    };

    let is_auth_health =
        pending.headers.path == "/health" && ctx.config.normalized_api_key().is_some();
    if pending.headers.method == "OPTIONS" && ctx.config.enable_cors && !is_auth_health {
        let _ = write_cors_preflight(&mut socket).await;
        return;
    }

    let started_at = Instant::now();
    let timestamp_unix_ms = now_unix_ms();
    let method = pending.headers.method.clone();
    let path = pending.headers.path.clone();

    let (status, model, tokens_per_second) = dispatch_request(&mut socket, &ctx, pending).await;
    let _ = socket.shutdown().await;
    let latency_ms = u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
    let _ = ctx.log_tx.try_send(ApiRequestLog {
        timestamp_unix_ms,
        method,
        path,
        model,
        status,
        latency_ms,
        tokens_per_second,
    });
}

async fn read_and_guard_headers(
    socket: &mut TcpStream,
    ctx: &ServerContext,
) -> Option<PendingHttpRequest> {
    let read_res = tokio::select! {
        biased;
        () = ctx.cancel.cancelled() => return None,
        res = tokio::time::timeout(HEADER_READ_TIMEOUT, read_http_headers(socket)) => res,
    };
    let pending = match read_res {
        Ok(Ok(Some(pending))) => pending,
        Ok(Err(HttpReadError::BadRequest(msg))) => {
            reply_pre_auth_error(socket, 400, "Bad Request", msg).await;
            return None;
        }
        Ok(Err(HttpReadError::PayloadTooLarge(msg))) => {
            reply_pre_auth_error(socket, 413, "Payload Too Large", msg).await;
            return None;
        }
        Ok(Ok(None)) | Ok(Err(HttpReadError::Io)) | Err(_) => return None,
    };

    if !validate_host_header(&pending.headers) {
        reply_pre_auth_error(
            socket,
            403,
            "Forbidden",
            "non-loopback Host header rejected",
        )
        .await;
        return None;
    }
    if !validate_origin_header(&pending.headers, ctx.config.enable_cors) {
        reply_pre_auth_error(socket, 403, "Forbidden", "cross-origin request rejected").await;
        return None;
    }
    Some(pending)
}

async fn reply_pre_auth_error(socket: &mut TcpStream, status: u16, reason: &str, msg: &str) {
    let _ = write_openai_error(socket, status, reason, "invalid_request_error", msg, false).await;
}

async fn dispatch_request(
    socket: &mut TcpStream,
    ctx: &ServerContext,
    pending: PendingHttpRequest,
) -> (u16, Option<String>, Option<f64>) {
    let cors = ctx.config.enable_cors;
    if pending.headers.path == "/health" {
        let health_cors = cors && ctx.config.normalized_api_key().is_none();
        if pending.headers.method != "GET" {
            let st = write_openai_error(
                socket,
                405,
                "Method Not Allowed",
                "invalid_request_error",
                "GET required",
                health_cors,
            )
            .await
            .unwrap_or(405);
            return (st, None, None);
        }
        let _ = write_json_response(socket, 200, "OK", "{\"status\":\"ok\"}", health_cors).await;
        return (200, None, None);
    }

    if let Some(expected_key) = ctx.config.normalized_api_key()
        && !check_bearer_auth(&pending.headers, expected_key)
    {
        let st = write_openai_error(
            socket,
            401,
            "Unauthorized",
            "authentication_error",
            "invalid or missing bearer token",
            cors,
        )
        .await
        .unwrap_or(401);
        return (st, None, None);
    }

    dispatch_v1_route(socket, ctx, pending).await
}

async fn dispatch_v1_route(
    socket: &mut TcpStream,
    ctx: &ServerContext,
    pending: PendingHttpRequest,
) -> (u16, Option<String>, Option<f64>) {
    let cors = ctx.config.enable_cors;
    match (
        pending.headers.method.as_str(),
        pending.headers.path.as_str(),
    ) {
        ("GET", "/v1/models") => (handle_list_models(socket, ctx).await, None, None),
        ("POST", "/v1/chat/completions") => handle_chat_route(socket, ctx, pending).await,
        (_, "/v1/models" | "/v1/chat/completions") => {
            let st = write_openai_error(
                socket,
                405,
                "Method Not Allowed",
                "invalid_request_error",
                "method not allowed",
                cors,
            )
            .await
            .unwrap_or(405);
            (st, None, None)
        }
        _ => {
            let st = write_openai_error(
                socket,
                404,
                "Not Found",
                "invalid_request_error",
                "route not found",
                cors,
            )
            .await
            .unwrap_or(404);
            (st, None, None)
        }
    }
}

async fn handle_chat_route(
    socket: &mut TcpStream,
    ctx: &ServerContext,
    pending: PendingHttpRequest,
) -> (u16, Option<String>, Option<f64>) {
    let cors = ctx.config.enable_cors;
    if !validate_json_content_type(&pending.headers) {
        let st = write_openai_error(
            socket,
            415,
            "Unsupported Media Type",
            "invalid_request_error",
            "Content-Type must be application/json",
            cors,
        )
        .await
        .unwrap_or(415);
        return (st, None, None);
    }
    let raw_body = match read_request_body_or_reply(socket, ctx, pending, cors).await {
        Ok(body) => body,
        Err(status) => return (status, None, None),
    };
    handle_chat_completions(socket, ctx, &raw_body).await
}

async fn read_request_body_or_reply(
    socket: &mut TcpStream,
    ctx: &ServerContext,
    pending: PendingHttpRequest,
    cors: bool,
) -> Result<Vec<u8>, u16> {
    let body_res = tokio::select! {
        biased;
        () = ctx.cancel.cancelled() => return Err(503),
        res = tokio::time::timeout(BODY_READ_TIMEOUT, read_http_body(socket, pending)) => res,
    };
    match body_res {
        Ok(Ok(body)) => Ok(body),
        Ok(Err(HttpReadError::BadRequest(msg))) => {
            let st = write_openai_error(
                socket,
                400,
                "Bad Request",
                "invalid_request_error",
                msg,
                cors,
            )
            .await
            .unwrap_or(400);
            Err(st)
        }
        Ok(Err(HttpReadError::PayloadTooLarge(msg))) => {
            let st = write_openai_error(
                socket,
                413,
                "Payload Too Large",
                "invalid_request_error",
                msg,
                cors,
            )
            .await
            .unwrap_or(413);
            Err(st)
        }
        Ok(Err(HttpReadError::Io)) => Err(400),
        Err(_) => {
            let st = write_openai_error(
                socket,
                408,
                "Request Timeout",
                "invalid_request_error",
                "request body read timed out",
                cors,
            )
            .await
            .unwrap_or(408);
            Err(st)
        }
    }
}

async fn handle_list_models(socket: &mut TcpStream, ctx: &ServerContext) -> u16 {
    let storage = Arc::clone(&ctx.storage);
    let Ok(Ok(models)) = tokio::task::spawn_blocking(move || storage.list_models()).await else {
        return write_openai_error(
            socket,
            500,
            "Internal Server Error",
            "server_error",
            "failed to query registered models",
            ctx.config.enable_cors,
        )
        .await
        .unwrap_or(500);
    };
    let payload = format_gguf_models_json(models);
    let _ = write_json_response(socket, 200, "OK", &payload, ctx.config.enable_cors).await;
    200
}

async fn handle_chat_completions(
    socket: &mut TcpStream,
    ctx: &ServerContext,
    raw_body: &[u8],
) -> (u16, Option<String>, Option<f64>) {
    let cors = ctx.config.enable_cors;
    let (body_json, req_model, _stream) = match parse_chat_body(raw_body) {
        Ok(parsed) => parsed,
        Err((maybe_model, msg)) => {
            let st = write_openai_error(
                socket,
                400,
                "Bad Request",
                "invalid_request_error",
                msg,
                cors,
            )
            .await
            .unwrap_or(400);
            return (st, maybe_model, None);
        }
    };
    let lease = match ensure_gguf_upstream(ctx, &req_model).await {
        Ok(lease) => lease,
        Err((code, msg)) => {
            let st =
                write_openai_error(socket, code, status_reason(code), "model_error", &msg, cors)
                    .await
                    .unwrap_or(code);
            return (st, Some(req_model), None);
        }
    };
    let (status, tps) = proxy_chat_completions(
        ProxyUpstream {
            http: &ctx.http,
            url: &lease.base_url,
            api_key: lease.api_key.as_deref(),
            enable_cors: cors,
            cancel: &ctx.cancel,
        },
        body_json,
        socket,
    )
    .await
    .unwrap_or((502, None));
    drop(lease);
    (status, Some(req_model), tps)
}

async fn ensure_gguf_upstream(
    ctx: &ServerContext,
    model_key: &str,
) -> Result<UpstreamLease, (u16, String)> {
    let storage = Arc::clone(&ctx.storage);
    let models = tokio::task::spawn_blocking(move || storage.list_models())
        .await
        .map_err(|e| (500_u16, format!("storage join error: {e}")))?
        .map_err(|e| (500_u16, e.to_string()))?;
    let spec = {
        let guard = match ctx.offload_plans.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let vram_saver = match ctx.vram_saver.read() {
            Ok(g) => *g,
            Err(poisoned) => *poisoned.into_inner(),
        };
        let default_ctx = ctx
            .default_ctx_size
            .load(std::sync::atomic::Ordering::Acquire);
        let vision_enabled = ctx
            .default_vision_enabled
            .load(std::sync::atomic::Ordering::Acquire);
        build_gguf_launch_spec(
            models,
            model_key,
            &guard,
            vram_saver,
            default_ctx,
            vision_enabled,
        )?
    };
    ctx.upstream
        .resolve_model_lease(spec, &ctx.cancel)
        .await
        .map_err(|err| match err {
            CoreError::Timeout(msg) => (504_u16, msg),
            CoreError::NotFound { .. } => (404_u16, err.to_string()),
            CoreError::Cancelled => (503_u16, "server shutting down".to_owned()),
            CoreError::Backend { message, .. } if message.starts_with(BUSY_LEASE_ERR_PREFIX) => {
                (503_u16, message)
            }
            other => (502_u16, other.to_string()),
        })
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0_i64, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}
