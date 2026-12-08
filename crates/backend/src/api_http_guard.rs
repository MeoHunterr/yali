use std::collections::HashMap;
use std::io::{self, ErrorKind};
use std::time::Duration;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use yali_core::{BackendKind, ModelDescriptor, OffloadPlan};

use crate::api_http::RawHttpHeaders;
use crate::llama_process::{LlamaLaunchSpec, VramSaverConfig};

const SOCKET_WRITE_TIMEOUT: Duration = Duration::from_secs(30);
const CORS_HEADERS: &str = "Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Authorization, Content-Type, Accept\r\n";

pub(crate) async fn write_all_timeout(socket: &mut TcpStream, bytes: &[u8]) -> io::Result<()> {
    tokio::time::timeout(SOCKET_WRITE_TIMEOUT, socket.write_all(bytes))
        .await
        .map_err(|_| io::Error::new(ErrorKind::TimedOut, "socket write timed out"))?
}

pub(crate) async fn flush_timeout(socket: &mut TcpStream) -> io::Result<()> {
    tokio::time::timeout(SOCKET_WRITE_TIMEOUT, socket.flush())
        .await
        .map_err(|_| io::Error::new(ErrorKind::TimedOut, "socket flush timed out"))?
}

pub(crate) fn validate_host_header(headers: &RawHttpHeaders) -> bool {
    let mut hosts = headers.header_values("host");
    let Some(host) = hosts.next() else {
        return false;
    };
    if hosts.next().is_some() {
        return false;
    }
    is_valid_loopback_host(host)
}

pub(crate) fn validate_origin_header(headers: &RawHttpHeaders, enable_cors: bool) -> bool {
    if enable_cors {
        return true;
    }
    headers
        .header_values("origin")
        .all(is_valid_loopback_origin)
}

pub(crate) fn validate_json_content_type(headers: &RawHttpHeaders) -> bool {
    let mut values = headers.header_values("content-type");
    let Some(raw) = values.next() else {
        return false;
    };
    if values.next().is_some() {
        return false;
    }
    raw.split(';')
        .next()
        .map(str::trim)
        .is_some_and(|media_type| media_type.eq_ignore_ascii_case("application/json"))
}

pub(crate) fn is_valid_loopback_origin(origin: &str) -> bool {
    let bytes = origin.as_bytes();
    let rest = if bytes.len() >= 7 && bytes[..7].eq_ignore_ascii_case(b"http://") {
        &origin[7..]
    } else if bytes.len() >= 8 && bytes[..8].eq_ignore_ascii_case(b"https://") {
        &origin[8..]
    } else {
        return false;
    };
    is_valid_loopback_host(rest)
}

pub(crate) fn is_valid_loopback_host(host: &str) -> bool {
    if host.is_empty()
        || host.bytes().any(|b| b <= 0x20 || b == 0x7F)
        || host.contains('@')
        || host.contains('/')
    {
        return false;
    }
    if let Some(after_ipv6) = host.strip_prefix("[::1]") {
        return match after_ipv6 {
            "" => true,
            rest => rest.strip_prefix(':').is_some_and(is_valid_tcp_port),
        };
    }
    let (name, port_opt) = match host.split_once(':') {
        Some((n, p)) => (n, Some(p)),
        None => (host, None),
    };
    let host_ok = name == "127.0.0.1" || name.eq_ignore_ascii_case("localhost");
    host_ok && port_opt.is_none_or(is_valid_tcp_port)
}

fn is_valid_tcp_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|p| p > 0)
}

pub(crate) fn check_bearer_auth(headers: &RawHttpHeaders, expected_key: &str) -> bool {
    let mut auth_headers = headers.header_values("authorization");
    let Some(header_val) = auth_headers.next() else {
        return false;
    };
    if auth_headers.next().is_some() {
        return false;
    }
    let Some((scheme, rest)) = header_val.split_once(' ') else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("bearer") {
        return false;
    }
    // Hash both sides to fixed 32-byte digests so comparison never leaks key length via early exit.
    let token_digest = Sha256::digest(rest.trim().as_bytes());
    let expected_digest = Sha256::digest(expected_key.as_bytes());
    let mut diff = 0_u8;
    for (&a, &b) in token_digest.iter().zip(expected_digest.iter()) {
        diff |= a ^ b;
    }
    std::hint::black_box(diff) == 0
}

pub(crate) fn cors_block(enable_cors: bool) -> &'static str {
    if enable_cors { CORS_HEADERS } else { "" }
}

pub(crate) async fn write_cors_preflight(socket: &mut TcpStream) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 204 No Content\r\n{CORS_HEADERS}Content-Length: 0\r\nConnection: close\r\n\r\n"
    );
    write_all_timeout(socket, head.as_bytes()).await?;
    flush_timeout(socket).await
}

pub(crate) async fn write_json_response(
    socket: &mut TcpStream,
    status: u16,
    reason: &str,
    body: &str,
    enable_cors: bool,
) -> io::Result<()> {
    let cors = cors_block(enable_cors);
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\n{cors}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    write_all_timeout(socket, head.as_bytes()).await?;
    write_all_timeout(socket, body.as_bytes()).await?;
    flush_timeout(socket).await
}

pub(crate) async fn write_openai_error(
    socket: &mut TcpStream,
    status: u16,
    reason: &str,
    error_type: &str,
    message: &str,
    enable_cors: bool,
) -> io::Result<u16> {
    let payload = json!({
        "error": {
            "message": message,
            "type": error_type,
        }
    })
    .to_string();
    write_json_response(socket, status, reason, &payload, enable_cors).await?;
    Ok(status)
}

pub(crate) fn status_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Error",
    }
}

pub(crate) fn format_gguf_models_json(models: Vec<ModelDescriptor>) -> String {
    let mut gguf_models: Vec<ModelDescriptor> = models
        .into_iter()
        .filter(|m| m.backend == BackendKind::LlamaServerLocal)
        .collect();
    gguf_models.sort_by(|a, b| a.id.cmp(&b.id));
    let data: Vec<Value> = gguf_models
        .into_iter()
        .map(|m| {
            json!({
                "id": m.id,
                "object": "model",
                "created": 0,
                "owned_by": "local-gguf",
            })
        })
        .collect();
    json!({ "object": "list", "data": data }).to_string()
}

pub(crate) fn parse_chat_body(
    raw_body: &[u8],
) -> Result<(Value, String, bool), (Option<String>, &'static str)> {
    let Ok(body_json) = serde_json::from_slice::<Value>(raw_body) else {
        return Err((None, "malformed JSON request body"));
    };
    let req_model = body_json
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let Some(model) = req_model else {
        return Err((None, "field 'model' must be a non-empty string"));
    };
    let has_messages = body_json
        .get("messages")
        .and_then(Value::as_array)
        .is_some_and(|arr| !arr.is_empty());
    if !has_messages {
        return Err((Some(model), "field 'messages' must be a non-empty array"));
    }
    let stream = body_json
        .get("stream")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok((body_json, model, stream))
}

pub(crate) fn build_gguf_launch_spec(
    models: Vec<ModelDescriptor>,
    model_key: &str,
    offloads: &HashMap<String, OffloadPlan>,
    vram_saver: VramSaverConfig,
    default_ctx: u32,
    vision_enabled: bool,
) -> Result<LlamaLaunchSpec, (u16, String)> {
    let descriptor = models
        .into_iter()
        .find(|m| {
            m.backend == BackendKind::LlamaServerLocal
                && (m.id == model_key || m.display_name == model_key)
        })
        .ok_or_else(|| {
            (
                404_u16,
                format!("local GGUF model '{model_key}' is not registered"),
            )
        })?;
    let offload = offloads.get(&descriptor.id).copied();
    let base_ctx = default_ctx.clamp(1, yali_core::MAX_CONTEXT_LENGTH);
    let ctx_size = descriptor
        .gguf
        .as_ref()
        .map_or(base_ctx, |g| base_ctx.min(g.context_length.max(1)));
    LlamaLaunchSpec::new(&descriptor.location, ctx_size, offload)
        .and_then(|s| {
            s.with_mmproj_if_enabled(
                descriptor.mmproj_path.as_deref(),
                vision_enabled && descriptor.is_vision_capable(),
            )
        })
        .map(|s| s.with_vram_saver(vram_saver.flash_attention, vram_saver.kv_cache_quant))
        .map_err(|e| (400_u16, e.to_string()))
}
