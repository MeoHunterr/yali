use std::time::Duration;

use futures::StreamExt;
use reqwest::header::HeaderValue;
use reqwest::redirect::Policy;
use serde::de::DeserializeOwned;
use yali_core::CoreError;

use crate::error::HubError;

pub const YALI_USER_AGENT: &str = concat!("yali/", env!("CARGO_PKG_VERSION"));
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(30);
pub(crate) const MAX_JSON_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAX_README_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const MAX_ERROR_RESPONSE_BYTES: usize = 16 * 1024;
pub(crate) const ERROR_SNIPPET_CHARS: usize = 240;

pub(crate) fn build_http_client(
    connect_timeout: Duration,
    read_timeout: Duration,
) -> Result<reqwest::Client, HubError> {
    reqwest::Client::builder()
        .connect_timeout(connect_timeout)
        .read_timeout(read_timeout)
        .user_agent(HeaderValue::from_static(YALI_USER_AGENT))
        .build()
        .map_err(HubError::from)
}

pub(crate) fn build_http_client_with_redirect(
    connect_timeout: Duration,
    read_timeout: Duration,
    redirect_policy: Policy,
) -> Result<reqwest::Client, HubError> {
    reqwest::Client::builder()
        .connect_timeout(connect_timeout)
        .read_timeout(read_timeout)
        .redirect(redirect_policy)
        .user_agent(HeaderValue::from_static(YALI_USER_AGENT))
        .build()
        .map_err(HubError::from)
}

pub(crate) async fn read_bounded_bytes(
    resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, CoreError> {
    if let Some(len) = resp.content_length()
        && len > max_bytes as u64
    {
        return Err(CoreError::Serialization(format!(
            "HTTP response exceeded {max_bytes} byte safety limit"
        )));
    }
    let mut stream = resp.bytes_stream();
    let mut out = Vec::new();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(HubError::from)?;
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(CoreError::Serialization(format!(
                "HTTP response exceeded {max_bytes} byte safety limit"
            )));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

pub(crate) async fn read_truncated_error_bytes(
    resp: reqwest::Response,
    max_bytes: usize,
) -> Vec<u8> {
    let mut stream = resp.bytes_stream();
    let mut out = Vec::new();
    while out.len() < max_bytes {
        match stream.next().await {
            Some(Ok(chunk)) => {
                let remaining = max_bytes.saturating_sub(out.len());
                out.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
            }
            Some(Err(_)) | None => break,
        }
    }
    out
}

pub(crate) async fn decode_json_response<T: DeserializeOwned>(
    resp: reqwest::Response,
    endpoint: &str,
    include_auth_hint: bool,
) -> Result<T, CoreError> {
    let status = resp.status();
    if !status.is_success() {
        let bytes = read_truncated_error_bytes(resp, MAX_ERROR_RESPONSE_BYTES).await;
        let snippet = truncate_snippet(&bytes, ERROR_SNIPPET_CHARS);
        let detail = if include_auth_hint && matches!(status.as_u16(), 401 | 403) {
            format!("gated or unauthorized access (configure HF token): {snippet}")
        } else {
            snippet
        };
        return Err(HubError::HttpStatus {
            status: status.as_u16(),
            endpoint: endpoint.to_owned(),
            message: detail,
        }
        .into());
    }
    let bytes = read_bounded_bytes(resp, MAX_JSON_RESPONSE_BYTES).await?;
    serde_json::from_slice::<T>(&bytes).map_err(|err| {
        HubError::Decode {
            endpoint: endpoint.to_owned(),
            message: err.to_string(),
            snippet: truncate_snippet(&bytes, ERROR_SNIPPET_CHARS),
        }
        .into()
    })
}

pub(crate) fn truncate_snippet(bytes: &[u8], max_chars: usize) -> String {
    let raw = String::from_utf8_lossy(bytes);
    let compact: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = compact.chars().take(max_chars).collect();
    if compact.chars().count() > max_chars {
        out.push('…');
    }
    out
}

pub(crate) fn is_https_or_loopback_http(url: &str) -> bool {
    let trimmed = url.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 8 && bytes[..8].eq_ignore_ascii_case(b"https://") {
        return true;
    }
    if bytes.len() < 7 || !bytes[..7].eq_ignore_ascii_case(b"http://") {
        return false;
    }
    let after_scheme = &trimmed[7..];
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    if authority.contains('@') {
        return false;
    }
    if let Some(after_ipv6) = authority.strip_prefix("[::1]") {
        return after_ipv6.is_empty() || after_ipv6.starts_with(':');
    }
    let host = authority.split_once(':').map_or(authority, |(h, _)| h);
    host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost")
}
