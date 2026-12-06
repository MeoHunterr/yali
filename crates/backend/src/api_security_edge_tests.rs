use std::collections::HashMap;
use std::error::Error;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use yali_core::{ApiServerConfig, BackendKind, ModelDescriptor};

use crate::api_proxy_payload::sanitize_openai_chat_request;
use crate::api_server::LocalApiServer;
use crate::mock_server::{MockHttpServer, MockModelStorage, MockReply, StaticUpstream};

type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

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

fn ephemeral_default_config() -> ApiServerConfig {
    ApiServerConfig {
        port: 0,
        ..ApiServerConfig::default()
    }
}

async fn start_server(
    config: ApiServerConfig,
    upstream_url: String,
) -> Result<LocalApiServer, Box<dyn Error + Send + Sync>> {
    let (log_tx, _log_rx) = mpsc::channel(32);
    let srv = LocalApiServer::start_with_upstream(
        config,
        MockModelStorage::with_models(vec![gguf("qwen")]),
        Arc::new(StaticUpstream(upstream_url)),
        Arc::new(RwLock::new(HashMap::new())),
        log_tx,
    )
    .await?;
    Ok(srv)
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
async fn rejects_multibyte_utf8_origin_without_panicking() -> TestResult {
    let srv = start_server(ephemeral_default_config(), "http://127.0.0.1:9".to_owned()).await?;
    let port = srv.port();
    let req = format!("GET /health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: éééé\r\n\r\n");
    let resp = raw_http_exchange(port, req.as_bytes()).await?;
    assert!(
        resp.starts_with("HTTP/1.1 403 Forbidden"),
        "expected 403 for multibyte UTF-8 Origin, got: {resp:?}"
    );
    srv.stop().await;
    Ok(())
}

#[tokio::test]
async fn options_health_omits_cors_when_auth_configured() -> TestResult {
    let srv = start_server(
        ApiServerConfig {
            port: 0,
            enable_cors: true,
            api_key: Some("sk-secret-key".to_owned()),
        },
        "http://127.0.0.1:9".to_owned(),
    )
    .await?;
    let port = srv.port();
    let req = format!(
        "OPTIONS /health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: https://evil.example\r\n\r\n"
    );
    let resp = raw_http_exchange(port, req.as_bytes()).await?;
    assert!(
        !resp
            .to_ascii_lowercase()
            .contains("access-control-allow-origin"),
        "OPTIONS /health must not emit CORS when auth is configured: {resp:?}"
    );
    assert!(
        resp.starts_with("HTTP/1.1 405 Method Not Allowed"),
        "expected 405 on OPTIONS /health under auth, got: {resp:?}"
    );
    srv.stop().await;
    Ok(())
}

#[tokio::test]
async fn rejects_duplicate_content_type_and_rfc9112_header_smuggling() -> TestResult {
    let srv = start_server(ephemeral_default_config(), "http://127.0.0.1:9".to_owned()).await?;
    let port = srv.port();
    let body = r#"{"model":"qwen","messages":[{"role":"user","content":"hi"}]}"#;

    let dup_ct = raw_http_exchange(
        port,
        format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .await?;
    assert!(
        dup_ct.starts_with("HTTP/1.1 415 Unsupported Media Type"),
        "expected 415 for duplicate Content-Type, got: {dup_ct:?}"
    );

    let space_before_colon = raw_http_exchange(
        port,
        format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length : {}\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .await?;
    assert!(
        space_before_colon.starts_with("HTTP/1.1 400 Bad Request"),
        "expected 400 for whitespace before colon, got: {space_before_colon:?}"
    );

    let bare_lf = raw_http_exchange(
        port,
        format!(
            "GET /health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Smuggle: a\nContent-Length: 99\r\n\r\n"
        )
        .as_bytes(),
    )
    .await?;
    assert!(
        bare_lf.starts_with("HTTP/1.1 400 Bad Request"),
        "expected 400 for bare LF in header, got: {bare_lf:?}"
    );

    srv.stop().await;
    Ok(())
}

#[tokio::test]
async fn semaphore_saturation_returns_503_without_stalling_accept_loop() -> TestResult {
    let srv = start_server(ephemeral_default_config(), "http://127.0.0.1:9".to_owned()).await?;
    let port = srv.port();

    let mut held = Vec::with_capacity(64);
    for _ in 0..64 {
        let mut conn = TcpStream::connect(("127.0.0.1", port)).await?;
        conn.write_all(b"GET /health HTTP/1.1\r\n").await?;
        held.push(conn);
    }
    tokio::time::sleep(Duration::from_millis(50)).await;

    let overload_resp = raw_http_exchange(
        port,
        format!("GET /health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes(),
    )
    .await?;
    assert!(
        overload_resp.starts_with("HTTP/1.1 503 Service Unavailable"),
        "expected 503 when 64 connections are saturated, got: {overload_resp:?}"
    );

    drop(held);
    srv.stop().await;
    Ok(())
}

#[tokio::test]
async fn chunked_handles_split_crlf_bad_terminator_and_oversized_trailer() -> TestResult {
    let upstream = MockHttpServer::start(vec![MockReply::Json {
        status: "200 OK",
        body: json!({
            "id": "chatcmpl-split",
            "object": "chat.completion",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "split-ok"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
        })
        .to_string(),
    }])
    .await?;
    let srv = start_server(ephemeral_default_config(), upstream.base_url.clone()).await?;
    let port = srv.port();

    let body = r#"{"model":"qwen","messages":[{"role":"user","content":"hi"}]}"#;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
    let head = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.flush().await?;
    tokio::time::sleep(Duration::from_millis(20)).await;
    stream.write_all(format!("\n{body}\r").as_bytes()).await?;
    stream.flush().await?;
    tokio::time::sleep(Duration::from_millis(20)).await;
    stream.write_all(b"\n0\r\n\r\n").await?;
    stream.flush().await?;
    let mut resp = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut resp)).await;
    let resp_text = String::from_utf8_lossy(&resp);
    assert!(resp_text.starts_with("HTTP/1.1 200 OK"), "got: {resp_text}");
    assert!(resp_text.contains("split-ok"));

    let bad_term = raw_http_exchange(
        port,
        format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{{}}XX0\r\n\r\n"
        )
        .as_bytes(),
    )
    .await?;
    assert!(bad_term.starts_with("HTTP/1.1 400 Bad Request"));

    let huge_trailer = raw_http_exchange(
        port,
        format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n0\r\nX-Big: {}\r\n\r\n",
            "z".repeat(1200)
        )
        .as_bytes(),
    )
    .await?;
    assert!(huge_trailer.starts_with("HTTP/1.1 400 Bad Request"));

    srv.stop().await;
    Ok(())
}

#[test]
fn proxy_allowlist_bounds_max_tokens_n_and_response_format() {
    let raw = json!({
        "model": "qwen",
        "messages": [{"role": "user", "content": "hi"}],
        "max_tokens": u64::MAX,
        "max_completion_tokens": 256,
        "n": 1000,
        "response_format": { "type": "grammar", "grammar": "root ::= \"x\"" }
    });
    let clean = sanitize_openai_chat_request(raw);
    assert!(clean.get("max_tokens").is_none());
    assert_eq!(clean["max_completion_tokens"], 256);
    assert!(clean.get("n").is_none());
    assert!(clean.get("response_format").is_none());

    let valid = sanitize_openai_chat_request(json!({
        "model": "qwen",
        "messages": [{"role": "user", "content": "hi"}],
        "n": 2,
        "response_format": { "type": "json_object" }
    }));
    assert_eq!(valid["n"], 2);
    assert_eq!(valid["response_format"]["type"], "json_object");
}

#[tokio::test]
async fn chunked_rejects_wire_byte_exhaustion_via_extensions() -> TestResult {
    let srv = start_server(ephemeral_default_config(), "http://127.0.0.1:9".to_owned()).await?;
    let port = srv.port();
    let stream = TcpStream::connect(("127.0.0.1", port)).await?;
    let (mut reader, mut writer) = stream.into_split();
    let headers = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n"
    );
    let read_task = tokio::spawn(async move {
        let mut buf = vec![0_u8; 2048];
        match tokio::time::timeout(Duration::from_secs(5), reader.read(&mut buf)).await {
            Ok(Ok(n)) => Ok(String::from_utf8_lossy(&buf[..n]).into_owned()),
            Ok(Err(err)) => Err(err),
            Err(_) => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "timed out waiting for 413",
            )),
        }
    });

    writer.write_all(headers.as_bytes()).await?;
    let unit = format!("1;{}\r\na\r\n", "x".repeat(900));
    for _ in 0..18_600 {
        if writer.write_all(unit.as_bytes()).await.is_err() {
            break;
        }
    }
    let resp = read_task.await??;
    assert!(
        resp.starts_with("HTTP/1.1 413 Payload Too Large"),
        "expected 413 for chunked wire-byte exhaustion, got: {resp:?}"
    );
    srv.stop().await;
    Ok(())
}
