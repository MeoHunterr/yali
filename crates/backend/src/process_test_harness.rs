#![allow(clippy::too_many_lines)]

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
use yali_core::{
    BackendKind, CancellationToken, ChatMessage, ConversationId, EventSink, GenerationParams,
    InferenceProvider, InferenceRequest, MessageId, ModelDescriptor, OffloadPlan, RequestId, Role,
    StreamEvent,
};

use crate::http_client::bounded_event_channel;
use crate::mock_server::{RecordedHttpRequest, read_http_request};
use crate::provider::UnifiedInferenceProvider;

pub(crate) type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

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
                "#!/bin/sh\nYALI_MOCK_LLAMA_ARGS=\"$*\" exec \"{}\" --exact process_test_harness::mock_llama_daemon_entry --nocapture\n",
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

#[cfg(unix)]
pub(crate) fn create_dummy_gguf(name: &str) -> Result<PathBuf, std::io::Error> {
    let dir = std::env::temp_dir().join(format!("yali-gguf-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    std::fs::write(&path, b"GGUF")?;
    Ok(path)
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
        _ => run_mock_daemon_http(&tokens, &raw_args).await?,
    }
    Ok(())
}

async fn run_mock_daemon_http(tokens: &[&str], raw_args: &str) -> TestResult {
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
    let fa_flag = parse_flag(tokens, "--flash-attn")
        .unwrap_or("none")
        .to_owned();
    let ctk_flag = parse_flag(tokens, "--cache-type-k")
        .unwrap_or("none")
        .to_owned();
    let ctv_flag = parse_flag(tokens, "--cache-type-v")
        .unwrap_or("none")
        .to_owned();
    let delay_ms: u64 = parse_flag(tokens, "--mock-delay-ms")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let expected_key = std::env::var("LLAMA_API_KEY").ok();
    let leaked_env = [
        "HF_TOKEN",
        "HUGGING_FACE_HUB_TOKEN",
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "AWS_SECRET_ACCESS_KEY",
        "GITHUB_TOKEN",
        "SSH_AUTH_SOCK",
    ]
    .iter()
    .any(|k| std::env::var_os(k).is_some());
    let has_cli_api_key = raw_args.contains("--api-key");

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
            socket.flush().await?;
            continue;
        }
        if !check_mock_auth(&req, expected_key.as_deref()) {
            let unauth = "HTTP/1.1 401 Unauthorized\r\nContent-Length: 26\r\nConnection: close\r\n\r\n{\"error\":\"unauthorized\"}  ";
            socket.write_all(unauth.as_bytes()).await?;
            socket.flush().await?;
            continue;
        }
        if req.path == "/props" {
            let body = format!(
                "{{\"default_generation_settings\":{{}},\"leaked_env\":{leaked_env},\"cli_key\":{has_cli_api_key},\"fa\":\"{fa_flag}\",\"ctk\":\"{ctk_flag}\",\"ctv\":\"{ctv_flag}\"}}"
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(resp.as_bytes()).await?;
            socket.flush().await?;
            continue;
        }
        let stem_c = stem.clone();
        let ctx_c = ctx.clone();
        let ngl_c = ngl.clone();
        let mm_c = mmproj_suffix.clone();
        tokio::spawn(async move {
            if delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
            let payload = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {{\"choices\":[{{\"delta\":{{\"content\":\"model={stem_c} ctx={ctx_c} ngl={ngl_c}{mm_c}\"}},\"finish_reason\":\"stop\"}}]}}\n\ndata: {{\"choices\":[],\"usage\":{{\"prompt_tokens\":5,\"completion_tokens\":3}}}}\n\ndata: [DONE]\n\n"
            );
            let _ = socket.write_all(payload.as_bytes()).await;
            let _ = socket.flush().await;
        });
    }
}

fn check_mock_auth(req: &RecordedHttpRequest, expected_key: Option<&str>) -> bool {
    let Some(expected) = expected_key else {
        return true;
    };
    req.header("authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|tok| tok == expected)
}

pub(crate) async fn stream_first_token(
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
            parent_id: None,
            model_label: None,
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
