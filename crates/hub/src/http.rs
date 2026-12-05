use std::time::Duration;

use reqwest::header::HeaderValue;
use serde::de::DeserializeOwned;
use yali_core::CoreError;

use crate::error::HubError;

pub const YALI_USER_AGENT: &str = "yali/0.2.0";
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(30);
const ERROR_SNIPPET_CHARS: usize = 240;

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

pub(crate) async fn decode_json_response<T: DeserializeOwned>(
    resp: reqwest::Response,
    endpoint: &str,
    include_auth_hint: bool,
) -> Result<T, CoreError> {
    let status = resp.status();
    let bytes = resp.bytes().await.map_err(HubError::from)?;
    if !status.is_success() {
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
