use std::collections::HashMap;
use std::error::Error;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc;
use yali_core::{
    ApiRequestLog, ApiServerConfig, BackendKind, CancellationToken, ChatMessage, ConversationId,
    CoreError, EventSink, GenerationParams, InferenceRequest, MessageId, ModelDescriptor,
    RequestId, Role, StreamEvent,
};

use crate::api_server::LocalApiServer;
use crate::http_client::{CancelSignal, EndpointConfig, HttpStreamClient, bounded_event_channel};
use crate::mock_server::{MockHttpServer, MockModelStorage, MockReply, StaticUpstream};

type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

fn gguf_descriptor(id: &str, path: &str) -> ModelDescriptor {
    ModelDescriptor {
        id: id.to_owned(),
        display_name: id.to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: path.to_owned(),
        gguf: None,
        mmproj_path: None,
        supports_reasoning: true,
        supports_vision: false,
    }
}

async fn start_static_server(
    config: ApiServerConfig,
    models: Vec<ModelDescriptor>,
    upstream_url: String,
) -> Result<(LocalApiServer, mpsc::Receiver<ApiRequestLog>), CoreError> {
    let (log_tx, log_rx) = mpsc::channel(32);
    let srv = LocalApiServer::start_with_upstream(
        config,
        MockModelStorage::with_models(models),
        Arc::new(StaticUpstream(upstream_url)),
        Arc::new(RwLock::new(HashMap::new())),
        log_tx,
    )
    .await?;
    Ok((srv, log_rx))
}

fn sample_stream_request(model_id: &str, url: String) -> Result<InferenceRequest, CoreError> {
    Ok(InferenceRequest {
        request_id: RequestId::new(1),
        model: ModelDescriptor {
            id: model_id.to_owned(),
            display_name: model_id.to_owned(),
            backend: BackendKind::OpenAiCompatible,
            location: url,
            gguf: None,
            mmproj_path: None,
            supports_reasoning: true,
            supports_vision: false,
        },
        messages: vec![ChatMessage {
            id: MessageId::new("m-1")?,
            conversation_id: ConversationId::new("c-1")?,
            role: Role::User,
            content: "Hi".to_owned(),
            images: Vec::new(),
            reasoning_content: None,
            metrics: None,
            created_at_unix_ms: 1,
        }],
        params: GenerationParams {
            thinking_enabled: true,
            ..GenerationParams::default()
        },
        offload_plan: None,
    })
}

#[tokio::test]
async fn health_and_cors_preflight_succeed_without_bearer_token() -> TestResult {
    let cfg = ApiServerConfig {
        port: 0,
        enable_cors: true,
        api_key: Some("sk-secret-42".to_owned()),
    };
    let (srv, mut log_rx) =
        start_static_server(cfg, Vec::new(), "http://127.0.0.1:9".to_owned()).await?;
    let base = format!("http://127.0.0.1:{}", srv.port());
    let client = reqwest::Client::new();

    let preflight = client
        .request(
            reqwest::Method::OPTIONS,
            format!("{base}/v1/chat/completions"),
        )
        .send()
        .await?;
    assert_eq!(preflight.status().as_u16(), 204);
    assert_eq!(
        preflight
            .headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some("*")
    );
    assert_eq!(
        client.get(format!("{base}/health")).send().await?.status(),
        200
    );
    let first_log = tokio::time::timeout(Duration::from_secs(1), log_rx.recv())
        .await?
        .ok_or("missing health log")?;
    assert_eq!(
        (first_log.path.as_str(), first_log.status),
        ("/health", 200)
    );
    srv.stop().await;
    Ok(())
}

#[tokio::test]
async fn v1_models_enforces_bearer_auth_and_lists_only_gguf_models() -> TestResult {
    let models = vec![
        gguf_descriptor("zeta-gguf", "/tmp/zeta.gguf"),
        gguf_descriptor("alpha-gguf", "/tmp/alpha.gguf"),
        ModelDescriptor {
            id: "remote-ollama".to_owned(),
            display_name: "remote-ollama".to_owned(),
            backend: BackendKind::Ollama,
            location: "http://127.0.0.1:11434".to_owned(),
            gguf: None,
            mmproj_path: None,
            supports_reasoning: false,
            supports_vision: false,
        },
    ];
    let cfg = ApiServerConfig {
        port: 0,
        enable_cors: true,
        api_key: Some("sk-secret-42".to_owned()),
    };
    let (srv, _log_rx) = start_static_server(cfg, models, "http://127.0.0.1:9".to_owned()).await?;
    let base = format!("http://127.0.0.1:{}", srv.port());
    let client = reqwest::Client::new();

    assert_eq!(
        client
            .get(format!("{base}/v1/models"))
            .send()
            .await?
            .status(),
        401
    );
    let payload: Value = client
        .get(format!("{base}/v1/models"))
        .bearer_auth("sk-secret-42")
        .send()
        .await?
        .json()
        .await?;
    let ids: Vec<&str> = payload["data"]
        .as_array()
        .ok_or("missing data")?
        .iter()
        .filter_map(|v| v["id"].as_str())
        .collect();
    assert_eq!(ids, vec!["alpha-gguf", "zeta-gguf"]);
    srv.stop().await;
    Ok(())
}

#[tokio::test]
async fn chat_completions_proxies_sse_stream_roundtrip() -> TestResult {
    let upstream = MockHttpServer::start(vec![MockReply::SseChunks {
        chunks: vec![
            b"data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"plan. \"}}]}\n\n".to_vec(),
            b"data: {\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\n".to_vec(),
            b"data: {\"choices\":[{\"delta\":{\"content\":\"Yali!\"},\"finish_reason\":\"stop\"}]}\n\n".to_vec(),
            b"data: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":4}}\n\n".to_vec(),
            b"data: [DONE]\n\n".to_vec(),
        ],
        chunk_delay: Duration::from_millis(5),
    }])
    .await?;

    let (srv, mut log_rx) = start_static_server(
        ApiServerConfig {
            port: 0,
            enable_cors: true,
            api_key: None,
        },
        vec![gguf_descriptor("qwen2.5-7b", "/m/q.gguf")],
        upstream.base_url.clone(),
    )
    .await?;

    let req = sample_stream_request("qwen2.5-7b", srv.endpoint_url())?;
    let (sink, mut rx) = bounded_event_channel(32);
    let dyn_sink: Arc<dyn EventSink> = sink;
    HttpStreamClient::new()?
        .stream_chat(
            BackendKind::OpenAiCompatible,
            &EndpointConfig::new(srv.endpoint_url()),
            req,
            dyn_sink.as_ref(),
            CancelSignal::from_token(CancellationToken::new()),
        )
        .await?;

    let (mut text, mut reasoning) = (String::new(), String::new());
    while let Ok(ev) = rx.try_recv() {
        match ev {
            StreamEvent::TokenDelta { delta, .. } => text.push_str(&delta),
            StreamEvent::ReasoningDelta { delta, .. } => reasoning.push_str(&delta),
            _ => {}
        }
    }
    assert_eq!(
        (reasoning.as_str(), text.as_str()),
        ("plan. ", "Hello Yali!")
    );
    let log = tokio::time::timeout(Duration::from_secs(1), log_rx.recv())
        .await?
        .ok_or("missing stream log")?;
    assert_eq!(
        (log.model.as_deref(), log.status),
        (Some("qwen2.5-7b"), 200)
    );
    assert!(log.tokens_per_second.is_some_and(|t| t > 0.0));
    srv.stop().await;
    Ok(())
}

#[tokio::test]
async fn chat_completions_proxies_non_streaming_json_roundtrip() -> TestResult {
    let upstream = MockHttpServer::start(vec![MockReply::Json {
        status: "200 OK",
        body: json!({
            "id": "chatcmpl-mock",
            "object": "chat.completion",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "Non-stream OK"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 8, "completion_tokens": 6, "total_tokens": 14},
            "timings": {"predicted_per_second": 91.5}
        })
        .to_string(),
    }])
    .await?;

    let (srv, mut log_rx) = start_static_server(
        ApiServerConfig {
            port: 0,
            enable_cors: false,
            api_key: None,
        },
        vec![gguf_descriptor("qwen2.5-7b", "/m/q.gguf")],
        upstream.base_url.clone(),
    )
    .await?;

    let resp = reqwest::Client::new()
        .post(format!("{}/chat/completions", srv.endpoint_url()))
        .json(&json!({
            "model": "qwen2.5-7b",
            "stream": false,
            "messages": [{"role": "user", "content": "Sync call"}]
        }))
        .send()
        .await?;
    assert!(resp.headers().get("access-control-allow-origin").is_none());
    let parsed: Value = resp.json().await?;
    assert_eq!(parsed["choices"][0]["message"]["content"], "Non-stream OK");

    let log = tokio::time::timeout(Duration::from_secs(1), log_rx.recv())
        .await?
        .ok_or("missing json log")?;
    assert_eq!((log.status, log.tokens_per_second), (200, Some(91.5)));
    srv.stop().await;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn chat_completions_starts_and_switches_gguf_models_on_demand() -> TestResult {
    use yali_core::OffloadPlan;

    use crate::llama_process::{LlamaServerConfig, LlamaServerManager};
    use crate::process_tests::{create_dummy_gguf, ensure_mock_launcher};

    let alpha = create_dummy_gguf("srv-alpha.gguf")?;
    let beta = create_dummy_gguf("srv-beta.gguf")?;
    let storage = MockModelStorage::with_models(vec![
        gguf_descriptor("srv-alpha", &alpha.display().to_string()),
        gguf_descriptor("srv-beta", &beta.display().to_string()),
    ]);
    let offloads = HashMap::from([(
        "srv-alpha".to_owned(),
        OffloadPlan {
            n_gpu_layers: 24,
            total_layers: 32,
            estimated_vram_bytes: 4_000_000_000,
            fits_entirely_in_vram: false,
        },
    )]);
    let llama = Arc::new(LlamaServerManager::new(LlamaServerConfig {
        binary_path: ensure_mock_launcher()?,
        startup_timeout: Duration::from_secs(5),
        health_poll_interval: Duration::from_millis(20),
        shutdown_timeout: Duration::from_secs(2),
        extra_args: Vec::new(),
    })?);
    let (log_tx, _log_rx) = mpsc::channel(16);
    let srv = LocalApiServer::start(
        ApiServerConfig {
            port: 0,
            enable_cors: true,
            api_key: None,
        },
        storage,
        Arc::clone(&llama),
        Arc::new(RwLock::new(offloads)),
        log_tx,
    )
    .await?;

    let http = reqwest::Client::new();
    for (model_id, expected) in [
        ("srv-alpha", "model=srv-alpha ctx=4096 ngl=24"),
        ("srv-beta", "model=srv-beta ctx=4096 ngl=0"),
    ] {
        let val: Value = http
            .post(format!("{}/chat/completions", srv.endpoint_url()))
            .json(&json!({ "model": model_id, "stream": false, "messages": [{"role": "user", "content": "hi"}] }))
            .send()
            .await?
            .json()
            .await?;
        assert_eq!(val["choices"][0]["message"]["content"], expected);
    }

    srv.stop().await;
    llama.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn local_api_server_reuses_warm_q8_0_engine_without_restart() -> Result<(), Box<dyn Error>> {
    use crate::api_test_ping::send_loopback_test_request;
    use crate::llama_process::{
        LlamaLaunchSpec, LlamaServerConfig, LlamaServerManager, VramSaverConfig,
    };
    use crate::process_test_harness::{create_dummy_gguf, ensure_mock_launcher};

    let model_path = create_dummy_gguf("srv-q8-reuse.gguf")?;
    let storage = MockModelStorage::with_models(vec![gguf_descriptor(
        "srv-q8-reuse",
        &model_path.display().to_string(),
    )]);
    let llama = Arc::new(LlamaServerManager::new(LlamaServerConfig {
        binary_path: ensure_mock_launcher()?,
        startup_timeout: Duration::from_secs(5),
        health_poll_interval: Duration::from_millis(20),
        shutdown_timeout: Duration::from_secs(2),
        extra_args: Vec::new(),
    })?);
    let warm_spec = LlamaLaunchSpec::new(&model_path, 4096, None)?
        .with_vram_saver(true, yali_core::KvCacheQuant::Q8_0);
    let cancel = CancellationToken::new();
    let _ = llama.ensure_running(warm_spec, &cancel).await?;
    let warm_pid = llama.active_pid().await.ok_or("missing warm pid")?;

    let (log_tx, _log_rx) = mpsc::channel(16);
    let srv = LocalApiServer::start(
        ApiServerConfig {
            port: 0,
            enable_cors: false,
            api_key: None,
        },
        storage,
        Arc::clone(&llama),
        Arc::new(RwLock::new(HashMap::new())),
        log_tx,
    )
    .await?;
    srv.set_vram_saver(VramSaverConfig::new(true, yali_core::KvCacheQuant::Q8_0));

    let http = reqwest::Client::new();
    let ping = send_loopback_test_request(&http, srv.port(), None, "srv-q8-reuse").await;
    assert_eq!(ping.status, 200, "unexpected ping error: {:?}", ping.error);
    assert_eq!(
        llama.active_pid().await,
        Some(warm_pid),
        "LocalApiServer must reuse warm Q8_0 llama-server PID without restarting to F16"
    );

    srv.stop().await;
    llama.shutdown().await?;
    Ok(())
}
