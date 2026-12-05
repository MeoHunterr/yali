use std::io::{self, ErrorKind};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use yali_core::{BackendKind, ModelDescriptor, OffloadPlan};

use crate::llama_process::LlamaLaunchSpec;

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;
const CORS_HEADERS: &str = "Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Authorization, Content-Type, Accept\r\n";

#[derive(Debug, Clone)]
pub(crate) struct RawHttpRequest {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl RawHttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

pub(crate) async fn read_http_request(
    socket: &mut TcpStream,
) -> io::Result<Option<RawHttpRequest>> {
    let mut buf = Vec::with_capacity(2048);
    let mut scratch = [0_u8; 2048];
    let header_end = loop {
        let n = socket.read(&mut scratch).await?;
        if n == 0 {
            if buf.is_empty() {
                return Ok(None);
            }
            return Err(io::Error::new(
                ErrorKind::UnexpectedEof,
                "connection closed mid-header",
            ));
        }
        buf.extend_from_slice(&scratch[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "HTTP header limit exceeded",
            ));
        }
    };

    let (method, path, headers, content_len, is_chunked, expect_continue) =
        parse_header_block(&buf[..header_end])?;
    if expect_continue {
        socket.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await?;
        socket.flush().await?;
    }

    let already = &buf[header_end + 4..];
    let body = if is_chunked {
        read_chunked_body(socket, already).await?
    } else {
        read_fixed_body(socket, already, content_len).await?
    };

    Ok(Some(RawHttpRequest {
        method,
        path,
        headers,
        body,
    }))
}

type ParsedHeaders = (String, String, Vec<(String, String)>, usize, bool, bool);

fn parse_header_block(header_bytes: &[u8]) -> io::Result<ParsedHeaders> {
    let text = std::str::from_utf8(header_bytes)
        .map_err(|_| io::Error::new(ErrorKind::InvalidData, "invalid utf-8 in HTTP headers"))?;
    let mut lines = text.split("\r\n");
    let req_line = lines
        .next()
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "missing request line"))?;
    let mut parts = req_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "missing HTTP method"))?
        .to_ascii_uppercase();
    let raw_target = parts
        .next()
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "missing request target"))?;
    let path = raw_target
        .split('?')
        .next()
        .unwrap_or(raw_target)
        .to_owned();

    let mut headers = Vec::new();
    let mut content_len = 0_usize;
    let mut is_chunked = false;
    let mut expect_continue = false;
    for line in lines.filter(|l| !l.is_empty()) {
        if let Some((name, val)) = line.split_once(':') {
            let k = name.trim().to_owned();
            let v = val.trim().to_owned();
            if k.eq_ignore_ascii_case("content-length") {
                content_len = v.parse::<usize>().map_err(|_| {
                    io::Error::new(ErrorKind::InvalidData, "invalid Content-Length")
                })?;
                if content_len > MAX_BODY_BYTES {
                    return Err(io::Error::new(
                        ErrorKind::InvalidData,
                        "request body exceeds limit",
                    ));
                }
            } else if k.eq_ignore_ascii_case("transfer-encoding") {
                is_chunked = v.to_ascii_lowercase().contains("chunked");
            } else if k.eq_ignore_ascii_case("expect") {
                expect_continue = v.to_ascii_lowercase().contains("100-continue");
            }
            headers.push((k, v));
        }
    }
    Ok((
        method,
        path,
        headers,
        content_len,
        is_chunked,
        expect_continue,
    ))
}

async fn read_fixed_body(
    socket: &mut TcpStream,
    already: &[u8],
    content_len: usize,
) -> io::Result<Vec<u8>> {
    if content_len == 0 {
        return Ok(Vec::new());
    }
    let mut body = Vec::with_capacity(content_len);
    let initial = already.len().min(content_len);
    body.extend_from_slice(&already[..initial]);
    let mut scratch = [0_u8; 4096];
    while body.len() < content_len {
        let want = (content_len - body.len()).min(scratch.len());
        let n = socket.read(&mut scratch[..want]).await?;
        if n == 0 {
            return Err(io::Error::new(
                ErrorKind::UnexpectedEof,
                "truncated HTTP request body",
            ));
        }
        body.extend_from_slice(&scratch[..n]);
    }
    Ok(body)
}

async fn read_chunked_body(socket: &mut TcpStream, already: &[u8]) -> io::Result<Vec<u8>> {
    let mut raw = already.to_vec();
    let mut out = Vec::new();
    let mut cursor = 0_usize;
    let mut scratch = [0_u8; 4096];

    loop {
        while raw[cursor..]
            .windows(2)
            .position(|w| w == b"\r\n")
            .is_none()
        {
            let n = socket.read(&mut scratch).await?;
            if n == 0 {
                return Err(io::Error::new(
                    ErrorKind::UnexpectedEof,
                    "eof in chunk size",
                ));
            }
            raw.extend_from_slice(&scratch[..n]);
        }
        let line_rel = raw[cursor..]
            .windows(2)
            .position(|w| w == b"\r\n")
            .unwrap_or(0);
        let size_str = std::str::from_utf8(&raw[cursor..cursor + line_rel])
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let chunk_len = usize::from_str_radix(size_str, 16)
            .map_err(|_| io::Error::new(ErrorKind::InvalidData, "invalid chunk hex size"))?;
        cursor += line_rel + 2;
        if out.len().saturating_add(chunk_len) > MAX_BODY_BYTES {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "chunked body too large",
            ));
        }
        let needed = cursor + chunk_len + 2;
        while raw.len() < needed {
            let n = socket.read(&mut scratch).await?;
            if n == 0 {
                return Err(io::Error::new(
                    ErrorKind::UnexpectedEof,
                    "eof in chunk data",
                ));
            }
            raw.extend_from_slice(&scratch[..n]);
        }
        if chunk_len == 0 {
            return Ok(out);
        }
        out.extend_from_slice(&raw[cursor..cursor + chunk_len]);
        cursor += chunk_len + 2;
    }
}

pub(crate) fn check_bearer_auth(req: &RawHttpRequest, expected_key: &str) -> bool {
    let Some(header_val) = req.header("authorization") else {
        return false;
    };
    let Some((scheme, rest)) = header_val.split_once(' ') else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("bearer") {
        return false;
    }
    let token = rest.trim().as_bytes();
    let expected = expected_key.as_bytes();
    if token.len() != expected.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (&a, &b) in token.iter().zip(expected.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

pub(crate) fn cors_block(enable_cors: bool) -> &'static str {
    if enable_cors { CORS_HEADERS } else { "" }
}

pub(crate) async fn write_cors_preflight(socket: &mut TcpStream) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 204 No Content\r\n{CORS_HEADERS}Content-Length: 0\r\nConnection: close\r\n\r\n"
    );
    socket.write_all(head.as_bytes()).await?;
    socket.flush().await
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
    socket.write_all(head.as_bytes()).await?;
    socket.write_all(body.as_bytes()).await?;
    socket.flush().await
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
        404 => "Not Found",
        405 => "Method Not Allowed",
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
    offloads: &std::collections::HashMap<String, OffloadPlan>,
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
    let ctx_size = descriptor
        .gguf
        .as_ref()
        .map_or(4096, |g| g.context_length.clamp(512, 8192));
    LlamaLaunchSpec::new(&descriptor.location, ctx_size, offload)
        .and_then(|s| s.with_mmproj(descriptor.mmproj_path.as_deref()))
        .map_err(|e| (400_u16, e.to_string()))
}
