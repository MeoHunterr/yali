use std::time::{Duration, Instant};

use serde_json::{Value, json};
use yali_core::BackendKind;

use crate::http_stream::read_bounded_bytes;

const LOOPBACK_TEST_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_TEST_RESPONSE_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopbackPingResult {
    pub status: u16,
    pub latency_ms: u64,
    pub reply_preview: Option<String>,
    pub error: Option<String>,
}

/// Fires a real loopback `POST /v1/chat/completions` (`max_tokens: 16`) against the local Model Server.
pub async fn send_loopback_test_request(
    client: &reqwest::Client,
    port: u16,
    api_key: Option<&str>,
    model_id: &str,
) -> LoopbackPingResult {
    let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
    let body = json!({
        "model": model_id,
        "messages": [{ "role": "user", "content": "Reply with OK." }],
        "max_tokens": 16,
        "stream": false,
    });
    let started = Instant::now();
    let mut req = client
        .post(&url)
        .header("Content-Type", "application/json")
        .timeout(LOOPBACK_TEST_TIMEOUT)
        .json(&body);
    if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
        req = req.bearer_auth(key);
    }

    let resp = match req.send().await {
        Ok(resp) => resp,
        Err(err) => {
            return LoopbackPingResult {
                status: 0,
                latency_ms: elapsed_ms(started),
                reply_preview: None,
                error: Some(format!("request failed: {err}")),
            };
        }
    };
    let status = resp.status().as_u16();
    let raw = read_bounded_bytes(BackendKind::OpenAiCompatible, resp, MAX_TEST_RESPONSE_BYTES)
        .await
        .unwrap_or_default();
    let latency_ms = elapsed_ms(started);
    let parsed = serde_json::from_slice::<Value>(&raw).ok();

    if (200..=299).contains(&status) {
        let preview = parsed
            .as_ref()
            .and_then(|v| v.pointer("/choices/0/message/content"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(80).collect());
        LoopbackPingResult {
            status,
            latency_ms,
            reply_preview: preview,
            error: None,
        }
    } else {
        let err_msg = parsed
            .as_ref()
            .and_then(|v| v.pointer("/error/message"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("HTTP {status}"));
        LoopbackPingResult {
            status,
            latency_ms,
            reply_preview: None,
            error: Some(err_msg),
        }
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}
