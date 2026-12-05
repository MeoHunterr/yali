use std::error::Error;
use std::io::Write;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(unix)]
use std::sync::OnceLock;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
#[cfg(unix)]
use yali_core::CoreError;
use yali_core::{
    BackendKind, CancellationToken, ChatMessage, ConversationId, EventSink, GenerationParams,
    InferenceProvider, InferenceRequest, MessageId, ModelDescriptor, OffloadPlan, RequestId, Role,
    StreamEvent,
};

use crate::http_client::{EndpointConfig, bounded_event_channel};
#[cfg(unix)]
use crate::llama_process::{LlamaLaunchSpec, LlamaServerConfig, LlamaServerManager};
use crate::mock_server::{MockHttpServer, MockReply, read_http_request};
use crate::provider::{BackendConfig, UnifiedInferenceProvider};

type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

#[cfg(unix)]
static LAUNCHER_PATH: OnceLock<Result<PathBuf, String>> = OnceLock::new();

#[cfg(unix)]
pub(crate) fn ensure_mock_launcher() -> Result<PathBuf, String> {
    LAUNCHER_PATH
        .get_or_init(|| {
            use std::os::unix::fs::PermissionsExt;

            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let dir = std::env::temp_dir().join(format!("yali-backend-test-{}", std::process::id()));
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let script_path = dir.join("mock-llama-server.sh");
            let script = format!(
                "#!/bin/sh\nYALI_MOCK_LLAMA_ARGS=\"$*\" exec \"{}\" --exact process_tests::mock_llama_daemon_entry --nocapture\n",
                exe.display()
            );
            {
                let mut file = std::fs::File::create(&script_path).map_err(|e| e.to_string())?;
                file.write_all(script.as_bytes()).map_err(|e| e.to_string())?;
                file.sync_all().map_err(|e| e.to_string())?;
            }
            let perms = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&script_path, perms).map_err(|e| e.to_string())?;
            Ok(script_path)
        })
        .clone()
}

fn parse_flag<'a>(tokens: &'a [&'a str], flag: &str) -> Option<&'a str> {
    tokens
        .windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1])
}

#[tokio::test]
async fn mock_llama_daemon_entry() -> TestResult {
    let Ok(raw_args) = std::env::var("YALI_MOCK_LLAMA_ARGS") else {
        return Ok(());
    };
    let tokens: Vec<&str> = raw_args.split_whitespace().collect();
    if tokens.contains(&"--version") {
        std::process::exit(0);
    }

    match parse_flag(&tokens, "--mock-mode") {
        Some("early-exit") => {
            let _ = writeln!(
                std::io::stderr(),
                "CUDA error: insufficient VRAM for layers"
            );
            let _ = std::io::stderr().flush();
            std::process::exit(2);
        }
        Some("hang") => {
            let _ = writeln!(std::io::stderr(), "stalled mmap while loading tensors");
            let _ = std::io::stderr().flush();
            tokio::time::sleep(Duration::from_secs(30)).await;
            std::process::exit(0);
        }
        _ => run_mock_daemon_http(&tokens).await?,
    }
    Ok(())
}

async fn run_mock_daemon_http(tokens: &[&str]) -> TestResult {
    let port: u16 = parse_flag(tokens, "--port")
        .ok_or("missing --port")?
        .parse()?;
    let model = parse_flag(tokens, "--model").unwrap_or("unknown");
    let stem = Path::new(model)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("model")
        .to_owned();
    let ctx = parse_flag(tokens, "--ctx-size").unwrap_or("0").to_owned();
    let ngl = parse_flag(tokens, "--n-gpu-layers")
        .unwrap_or("0")
        .to_owned();
    let mmproj_suffix = parse_flag(tokens, "--mmproj")
        .and_then(|p| Path::new(p).file_stem().and_then(|s| s.to_str()))
        .map(|s| format!(" mmproj={s}"))
        .unwrap_or_default();

    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let mut health_hits = 0_usize;

    loop {
        let (mut socket, _) = listener.accept().await?;
        let req = read_http_request(&mut socket).await?;
        if req.path == "/health" {
            health_hits += 1;
            let resp = if health_hits == 1 {
                "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 20\r\nConnection: close\r\n\r\n{\"status\":\"loading\"}"
            } else {
                "HTTP/1.1 200 OK\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"status\":\"ok\"}"
            };
            socket.write_all(resp.as_bytes()).await?;
        } else {
            let payload = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {{\"choices\":[{{\"delta\":{{\"content\":\"model={stem} ctx={ctx} ngl={ngl}{mmproj_suffix}\"}},\"finish_reason\":\"stop\"}}]}}\n\ndata: {{\"choices\":[],\"usage\":{{\"prompt_tokens\":5,\"completion_tokens\":3}}}}\n\ndata: [DONE]\n\n"
            );
            socket.write_all(payload.as_bytes()).await?;
        }
        socket.flush().await?;
    }
}

#[cfg(unix)]
pub(crate) fn create_dummy_gguf(name: &str) -> Result<PathBuf, std::io::Error> {
    let dir = std::env::temp_dir().join(format!("yali-gguf-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    std::fs::write(&path, b"GGUF")?;
    Ok(path)
}

#[cfg(unix)]
#[tokio::test]
async fn captures_stderr_on_early_exit_and_startup_timeout() -> TestResult {
    let launcher = ensure_mock_launcher()?;
    let gguf = create_dummy_gguf("broken.gguf")?;
    let spec = LlamaLaunchSpec::new(&gguf, 4096, None)?;

    let early_mgr = LlamaServerManager::new(LlamaServerConfig {
        binary_path: launcher.clone(),
        startup_timeout: Duration::from_secs(2),
        health_poll_interval: Duration::from_millis(20),
        shutdown_timeout: Duration::from_secs(1),
        extra_args: vec!["--mock-mode".to_owned(), "early-exit".to_owned()],
    })?;
    let early_err = early_mgr
        .ensure_running(spec.clone(), &CancellationToken::new())
        .await;
    assert!(matches!(
        &early_err,
        Err(CoreError::Backend { kind: BackendKind::LlamaServerLocal, message })
            if message.contains("insufficient VRAM")
    ));

    let hang_mgr = LlamaServerManager::new(LlamaServerConfig {
        binary_path: launcher,
        startup_timeout: Duration::from_millis(140),
        health_poll_interval: Duration::from_millis(25),
        shutdown_timeout: Duration::from_secs(1),
        extra_args: vec!["--mock-mode".to_owned(), "hang".to_owned()],
    })?;
    let hang_err = hang_mgr
        .ensure_running(spec, &CancellationToken::new())
        .await;
    assert!(matches!(
        &hang_err,
        Err(CoreError::Timeout(msg)) if msg.contains("stalled mmap")
    ));
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn reuses_identical_llama_server_and_terminates_on_model_switch() -> TestResult {
    let launcher = ensure_mock_launcher()?;
    let model_a = create_dummy_gguf("alpha.gguf")?;
    let model_b = create_dummy_gguf("beta.gguf")?;

    let manager = LlamaServerManager::new(LlamaServerConfig {
        binary_path: launcher,
        startup_timeout: Duration::from_secs(5),
        health_poll_interval: Duration::from_millis(25),
        shutdown_timeout: Duration::from_secs(2),
        extra_args: Vec::new(),
    })?;

    let plan_a = OffloadPlan {
        n_gpu_layers: 20,
        total_layers: 32,
        estimated_vram_bytes: 4_000_000_000,
        fits_entirely_in_vram: false,
    };
    let spec_a = LlamaLaunchSpec::new(&model_a, 4096, Some(plan_a))?;
    let url_a1 = manager
        .ensure_running(spec_a.clone(), &CancellationToken::new())
        .await?;
    let url_a2 = manager
        .ensure_running(spec_a, &CancellationToken::new())
        .await?;
    assert_eq!(url_a1, url_a2);

    let spec_b = LlamaLaunchSpec::new(&model_b, 8192, None)?;
    let url_b = manager
        .ensure_running(spec_b, &CancellationToken::new())
        .await?;
    assert_ne!(url_a1, url_b);
    assert!(reqwest::get(format!("{url_a1}/health")).await.is_err());

    manager.shutdown().await?;
    assert!(manager.active_endpoint().await.is_none());
    assert!(reqwest::get(format!("{url_b}/health")).await.is_err());
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn dropping_manager_kills_child_process_on_exit() -> TestResult {
    let launcher = ensure_mock_launcher()?;
    let model = create_dummy_gguf("drop-exit.gguf")?;
    let spec = LlamaLaunchSpec::new(&model, 4096, None)?;

    let url = {
        let manager = LlamaServerManager::new(LlamaServerConfig {
            binary_path: launcher,
            startup_timeout: Duration::from_secs(5),
            health_poll_interval: Duration::from_millis(25),
            shutdown_timeout: Duration::from_secs(1),
            extra_args: Vec::new(),
        })?;
        let started_url = manager
            .ensure_running(spec, &CancellationToken::new())
            .await?;
        assert!(reqwest::get(format!("{started_url}/health")).await.is_ok());
        started_url
    };

    for _ in 0..20 {
        if reqwest::get(format!("{url}/health")).await.is_err() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    Err("expected dropped LlamaServerManager to kill child process".into())
}

#[tokio::test]
async fn unified_provider_routes_ollama_and_openai_endpoints() -> TestResult {
    let ollama_server = MockHttpServer::start(vec![
        MockReply::Json {
            status: "200 OK",
            body: "{\"models\":[{\"name\":\"deepseek-r1:7b\"}]}".to_owned(),
        },
        MockReply::SseChunks {
            chunks: vec![
                b"data: {\"choices\":[{\"delta\":{\"content\":\"from-ollama\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_vec(),
            ],
            chunk_delay: Duration::ZERO,
        },
    ])
    .await?;

    let openai_server = MockHttpServer::start(vec![MockReply::SseChunks {
        chunks: vec![
            b"data: {\"choices\":[{\"delta\":{\"content\":\"from-openai\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_vec(),
        ],
        chunk_delay: Duration::ZERO,
    }])
    .await?;

    let provider = UnifiedInferenceProvider::new(BackendConfig {
        default_kind: BackendKind::Ollama,
        ollama: EndpointConfig::new(&ollama_server.base_url),
        openai_compatible: EndpointConfig::new(&openai_server.base_url).with_api_key("sk-1"),
        ..BackendConfig::default()
    })?;

    let ollama_models = provider.list_models().await?;
    assert_eq!(ollama_models.len(), 1);
    assert!(ollama_models[0].supports_reasoning);

    let t1 = stream_first_token(&provider, BackendKind::Ollama, "deepseek-r1:7b", "", None).await?;
    assert_eq!(t1, "from-ollama");
    let t2 =
        stream_first_token(&provider, BackendKind::OpenAiCompatible, "gpt-4o", "", None).await?;
    assert_eq!(t2, "from-openai");
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn unified_provider_spawns_and_streams_local_llama() -> TestResult {
    let launcher = ensure_mock_launcher()?;
    let local_gguf = create_dummy_gguf("qwen-local.gguf")?;

    let provider = UnifiedInferenceProvider::new(BackendConfig {
        default_kind: BackendKind::LlamaServerLocal,
        llama_server: LlamaServerConfig {
            binary_path: launcher,
            startup_timeout: Duration::from_secs(5),
            health_poll_interval: Duration::from_millis(25),
            shutdown_timeout: Duration::from_secs(2),
            extra_args: Vec::new(),
        },
        local_models_dir: local_gguf.parent().map(Path::to_path_buf),
        ..BackendConfig::default()
    })?;

    provider.health_check().await?;
    let local_models = provider.list_models().await?;
    assert!(local_models.iter().any(|m| m.id == "qwen-local"));

    let offload = Some(OffloadPlan {
        n_gpu_layers: 28,
        total_layers: 28,
        estimated_vram_bytes: 5_000_000_000,
        fits_entirely_in_vram: true,
    });
    let local_text = stream_first_token(
        &provider,
        BackendKind::LlamaServerLocal,
        "qwen-local",
        &local_gguf.display().to_string(),
        offload,
    )
    .await?;
    assert_eq!(local_text, "model=qwen-local ctx=4096 ngl=28");

    provider.shutdown().await?;
    Ok(())
}

async fn stream_first_token(
    provider: &UnifiedInferenceProvider,
    kind: BackendKind,
    model_id: &str,
    location: &str,
    offload_plan: Option<OffloadPlan>,
) -> Result<String, Box<dyn Error + Send + Sync>> {
    let loc = if location.is_empty() {
        "configured-default"
    } else {
        location
    };
    let conv_id = ConversationId::new("conv-route")?;
    let req = InferenceRequest {
        request_id: RequestId::new(1),
        model: ModelDescriptor {
            id: model_id.to_owned(),
            display_name: model_id.to_owned(),
            backend: kind,
            location: loc.to_owned(),
            gguf: None,
            mmproj_path: None,
            supports_reasoning: false,
            supports_vision: false,
        },
        messages: vec![ChatMessage {
            id: MessageId::new("m1")?,
            conversation_id: conv_id,
            role: Role::User,
            content: "ping".to_owned(),
            images: Vec::new(),
            reasoning_content: None,
            metrics: None,
            created_at_unix_ms: 1,
        }],
        params: GenerationParams::default(),
        offload_plan,
    };
    let (sink, mut rx) = bounded_event_channel(8);
    let dyn_sink: Arc<dyn EventSink> = sink;
    provider
        .stream_chat(req, dyn_sink, CancellationToken::new())
        .await?;
    while let Some(ev) = rx.recv().await {
        if let StreamEvent::TokenDelta { delta, .. } = ev {
            return Ok(delta);
        }
    }
    Err("no TokenDelta received".into())
}
