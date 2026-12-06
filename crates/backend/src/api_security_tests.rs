use std::collections::HashMap;
use std::error::Error;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use yali_core::{
    ApiServerConfig, BackendKind, BoxFuture, CancellationToken, CoreError, ModelDescriptor,
};

use crate::api_proxy::ApiUpstream;
use crate::api_server::LocalApiServer;
use crate::http_stream::read_bounded_bytes;
use crate::llama_process::LlamaLaunchSpec;
use crate::mock_server::{MockHttpServer, MockModelStorage, MockReply};
use crate::sse::{SseError, SseParser};

type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

struct CountingUpstream {
    url: String,
    calls: Arc<AtomicUsize>,
}

impl ApiUpstream for CountingUpstream {
    fn resolve_model_endpoint<'a>(
        &'a self,
        _spec: LlamaLaunchSpec,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<String, CoreError>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let url = self.url.clone();
        Box::pin(async move { Ok(url) })
    }
}

fn gguf(id: &str) -> ModelDescriptor {
    ModelDescriptor {
        id: id.to_owned(),
        display_name: id.to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: "/tmp/model.gguf".to_owned(),
        gguf: None,
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: false,
    }
}

async fn raw_http_exchange(port: u16, request: &[u8]) -> Result<String, std::io::Error> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
    stream.write_all(request).await?;
    stream.flush().await?;
    let mut resp = Vec::new();
    let mut buf = [0_u8; 4096];
    loop {
        match tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf)).await {
            Ok(Ok(0)) | Err(_) => break,
            Ok(Ok(n)) => resp.extend_from_slice(&buf[..n]),
            Ok(Err(err)) => return Err(err),
        }
    }
    Ok(String::from_utf8_lossy(&resp).into_owned())
}

#[tokio::test]
async fn rejects_unauthenticated_chunked_request_before_reading_body() -> TestResult {
    let calls = Arc::new(AtomicUsize::new(0));
    let (log_tx, _log_rx) = mpsc::channel(16);
    let srv = LocalApiServer::start_with_upstream(
        ApiServerConfig {
            port: 0,
            enable_cors: false,
            api_key: Some("sk-super-secret".to_owned()),
        },
        MockModelStorage::with_models(vec![gguf("qwen")]),
        Arc::new(CountingUpstream {
            url: "http://127.0.0.1:9".to_owned(),
            calls: Arc::clone(&calls),
        }),
        Arc::new(RwLock::new(HashMap::new())),
        log_tx,
    )
    .await?;

    let mut stream = TcpStream::connect(("127.0.0.1", srv.port())).await?;
    let headers = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n",
        srv.port()
    );
    stream.write_all(headers.as_bytes()).await?;
    stream.flush().await?;

    let mut buf = vec![0_u8; 2048];
    let n = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf)).await??;
    let response = String::from_utf8_lossy(&buf[..n]);
    assert!(response.starts_with("HTTP/1.1 401 Unauthorized"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    srv.stop().await;
    Ok(())
}

#[tokio::test]
async fn rejects_bad_host_cross_origin_and_text_plain_csrf_without_loading_model() -> TestResult {
    let calls = Arc::new(AtomicUsize::new(0));
    let (log_tx, _log_rx) = mpsc::channel(16);
    let srv = LocalApiServer::start_with_upstream(
        ApiServerConfig {
            port: 0,
            enable_cors: false,
            api_key: None,
        },
        MockModelStorage::with_models(vec![gguf("qwen")]),
        Arc::new(CountingUpstream {
            url: "http://127.0.0.1:9".to_owned(),
            calls: Arc::clone(&calls),
        }),
        Arc::new(RwLock::new(HashMap::new())),
        log_tx,
    )
    .await?;
    let port = srv.port();
    let body = r#"{"model":"qwen","messages":[{"role":"user","content":"hi"}]}"#;

    let bad_host = raw_http_exchange(
        port,
        format!("GET /health HTTP/1.1\r\nHost: evil.rebind.example:{port}\r\n\r\n").as_bytes(),
    )
    .await?;
    assert!(bad_host.starts_with("HTTP/1.1 403 Forbidden"));

    let bad_origin = raw_http_exchange(
        port,
        format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: https://evil.example\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .await?;
    assert!(bad_origin.starts_with("HTTP/1.1 403 Forbidden"));

    let text_plain = raw_http_exchange(
        port,
        format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .await?;
    assert!(text_plain.starts_with("HTTP/1.1 415 Unsupported Media Type"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    srv.stop().await;
    Ok(())
}

#[tokio::test]
async fn rejects_conflicting_framing_and_oversized_chunk_header_line() -> TestResult {
    let (log_tx, _log_rx) = mpsc::channel(16);
    let srv = LocalApiServer::start_with_upstream(
        ApiServerConfig {
            port: 0,
            ..ApiServerConfig::default()
        },
        MockModelStorage::with_models(vec![gguf("qwen")]),
        Arc::new(CountingUpstream {
            url: "http://127.0.0.1:9".to_owned(),
            calls: Arc::new(AtomicUsize::new(0)),
        }),
        Arc::new(RwLock::new(HashMap::new())),
        log_tx,
    )
    .await?;
    let port = srv.port();

    let dup_cl = raw_http_exchange(
        port,
        format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\n{{}}"
        )
        .as_bytes(),
    )
    .await?;
    assert!(dup_cl.starts_with("HTTP/1.1 400 Bad Request"));

    let cl_and_te = raw_http_exchange(
        port,
        format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"
        )
        .as_bytes(),
    )
    .await?;
    assert!(cl_and_te.starts_with("HTTP/1.1 400 Bad Request"));

    let huge_chunk_line = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n1;{}\r\n",
        "a".repeat(1200)
    );
    let chunk_err = raw_http_exchange(port, huge_chunk_line.as_bytes()).await?;
    assert!(chunk_err.starts_with("HTTP/1.1 400 Bad Request"));

    srv.stop().await;
    Ok(())
}

#[tokio::test]
async fn health_omits_cors_when_auth_configured() -> TestResult {
    let (log_tx, _log_rx) = mpsc::channel(16);
    let srv = LocalApiServer::start_with_upstream(
        ApiServerConfig {
            port: 0,
            enable_cors: true,
            api_key: Some("sk-key-12345".to_owned()),
        },
        MockModelStorage::with_models(vec![gguf("qwen")]),
        Arc::new(CountingUpstream {
            url: "http://127.0.0.1:9".to_owned(),
            calls: Arc::new(AtomicUsize::new(0)),
        }),
        Arc::new(RwLock::new(HashMap::new())),
        log_tx,
    )
    .await?;
    let client = reqwest::Client::new();
    let health = client
        .get(format!("http://127.0.0.1:{}/health", srv.port()))
        .send()
        .await?;
    assert_eq!(health.status(), 200);
    assert!(
        health
            .headers()
            .get("access-control-allow-origin")
            .is_none()
    );
    let unauth = client
        .get(format!("http://127.0.0.1:{}/v1/models", srv.port()))
        .bearer_auth("x")
        .send()
        .await?;
    assert_eq!(unauth.status(), 401);
    srv.stop().await;
    Ok(())
}

#[tokio::test]
async fn proxy_strips_non_openai_fields() -> TestResult {
    let upstream = MockHttpServer::start(vec![MockReply::Json {
        status: "200 OK",
        body: json!({
            "id": "chatcmpl-1",
            "object": "chat.completion",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 2, "completion_tokens": 1, "total_tokens": 3}
        })
        .to_string(),
    }])
    .await?;
    let (log_tx, _log_rx) = mpsc::channel(16);
    let srv = LocalApiServer::start_with_upstream(
        ApiServerConfig {
            port: 0,
            enable_cors: true,
            api_key: Some("sk-key-12345".to_owned()),
        },
        MockModelStorage::with_models(vec![gguf("qwen")]),
        Arc::new(CountingUpstream {
            url: upstream.base_url.clone(),
            calls: Arc::new(AtomicUsize::new(0)),
        }),
        Arc::new(RwLock::new(HashMap::new())),
        log_tx,
    )
    .await?;
    let payload = json!({
        "model": "qwen", "messages": [{"role": "user", "content": "hello"}],
        "temperature": 0.5, "max_tokens": -1, "slot_id": 2,
        "grammar": "root ::= \"evil\"", "n_predict": -1, "cache_prompt": false, "stream": false
    });
    let resp = reqwest::Client::new()
        .post(format!("{}/chat/completions", srv.endpoint_url()))
        .bearer_auth("sk-key-12345")
        .json(&payload)
        .send()
        .await?;
    assert_eq!(resp.status(), 200);
    let forwarded: Value = serde_json::from_str(&upstream.recorded_requests().await[0].body)?;
    for stripped in [
        "slot_id",
        "grammar",
        "n_predict",
        "cache_prompt",
        "max_tokens",
    ] {
        assert!(forwarded.get(stripped).is_none());
    }
    assert_eq!(forwarded["temperature"], 0.5);
    srv.stop().await;
    Ok(())
}

#[test]
fn sse_parser_caps_cumulative_data_lines_at_4_mib() {
    let mut parser = SseParser::new();
    let line = format!("data: {}\n", "x".repeat(8 * 1024));
    let mut hit_limit = false;
    for _ in 0..600 {
        if let Err(SseError::BufferLimitExceeded(_)) = parser.push_bytes(line.as_bytes()) {
            hit_limit = true;
            break;
        }
    }
    assert!(hit_limit, "expected cumulative data_bytes cap to trigger");
}

#[tokio::test]
async fn bounded_http_reader_rejects_oversized_response_body() -> TestResult {
    let server = MockHttpServer::start(vec![MockReply::Json {
        status: "200 OK",
        body: "a".repeat(8192),
    }])
    .await?;
    let resp = reqwest::Client::new().get(&server.base_url).send().await?;
    let err = read_bounded_bytes(BackendKind::OpenAiCompatible, resp, 1024).await;
    assert!(matches!(err, Err(CoreError::Serialization(_))));
    Ok(())
}

#[tokio::test]
async fn chunked_decoder_accepts_valid_chunks_and_rejects_oversized_chunk_size() -> TestResult {
    let upstream = MockHttpServer::start(vec![MockReply::Json {
        status: "200 OK",
        body: json!({
            "id": "chatcmpl-c",
            "object": "chat.completion",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "chunked-ok"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
        })
        .to_string(),
    }])
    .await?;

    let (log_tx, _log_rx) = mpsc::channel(16);
    let srv = LocalApiServer::start_with_upstream(
        ApiServerConfig {
            port: 0,
            enable_cors: false,
            api_key: None,
        },
        MockModelStorage::with_models(vec![gguf("qwen")]),
        Arc::new(CountingUpstream {
            url: upstream.base_url.clone(),
            calls: Arc::new(AtomicUsize::new(0)),
        }),
        Arc::new(RwLock::new(HashMap::new())),
        log_tx,
    )
    .await?;
    let port = srv.port();

    let p1 = r#"{"model":"qwen","#;
    let p2 = r#""messages":[{"role":"user","content":"hi"}]}"#;
    let valid_req = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json; charset=utf-8\r\nTransfer-Encoding: chunked\r\n\r\n{:x};ext=1\r\n{p1}\r\n{:x}\r\n{p2}\r\n0\r\n\r\n",
        p1.len(),
        p2.len()
    );
    let ok_resp = raw_http_exchange(port, valid_req.as_bytes()).await?;
    assert!(ok_resp.starts_with("HTTP/1.1 200 OK"));
    assert!(ok_resp.contains("chunked-ok"));

    let huge_req = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n1000001\r\n"
    );
    let huge_resp = raw_http_exchange(port, huge_req.as_bytes()).await?;
    assert!(huge_resp.starts_with("HTTP/1.1 413 Payload Too Large"));

    srv.stop().await;
    Ok(())
}
