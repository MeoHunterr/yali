use std::error::Error;
#[cfg(unix)]
use std::time::Duration;

use serde_json::Value;
#[cfg(unix)]
use yali_core::CancellationToken;
use yali_core::{
    BackendKind, ChatMessage, ConversationId, GenerationParams, InferenceRequest, MessageId,
    ModelDescriptor, RequestId, Role,
};

#[cfg(unix)]
use crate::llama_process::{LlamaLaunchSpec, LlamaServerConfig, LlamaServerManager};
#[cfg(unix)]
use crate::process_tests::{create_dummy_gguf, ensure_mock_launcher};
use crate::sse::{ParsedSseItem, SseParser};
use crate::wire_payload::WireChatRequest;

type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

#[test]
fn wire_payload_encodes_enable_thinking_and_ollama_think_flags() -> TestResult {
    let conv_id = ConversationId::new("conv-think")?;
    let mut req = InferenceRequest {
        request_id: RequestId::new(1),
        model: ModelDescriptor {
            id: "qwen3-8b".to_owned(),
            display_name: "Qwen3 8B".to_owned(),
            backend: BackendKind::LlamaServerLocal,
            location: "/models/qwen3-8b.gguf".to_owned(),
            gguf: None,
            mmproj_path: None,
            supports_reasoning: true,
            supports_vision: false,
        },
        messages: vec![ChatMessage {
            id: MessageId::new("m1")?,
            conversation_id: conv_id,
            role: Role::User,
            content: "2 + 2?".to_owned(),
            images: Vec::new(),
            reasoning_content: None,
            metrics: None,
            created_at_unix_ms: 1,
            parent_id: None,
            model_label: None,
        }],
        params: GenerationParams::for_model(None),
        offload_plan: None,
    };

    req.params.thinking_enabled = true;
    let llama_on: Value = serde_json::to_value(WireChatRequest::from_request(
        BackendKind::LlamaServerLocal,
        &req,
    ))?;
    assert_eq!(llama_on["chat_template_kwargs"]["enable_thinking"], true);
    assert!(llama_on.get("think").is_none());

    req.params.thinking_enabled = false;
    let llama_off: Value = serde_json::to_value(WireChatRequest::from_request(
        BackendKind::LlamaServerLocal,
        &req,
    ))?;
    assert_eq!(llama_off["chat_template_kwargs"]["enable_thinking"], false);

    req.model.backend = BackendKind::Ollama;
    let ollama_off: Value =
        serde_json::to_value(WireChatRequest::from_request(BackendKind::Ollama, &req))?;
    assert_eq!(ollama_off["think"], false);
    assert!(ollama_off.get("chat_template_kwargs").is_none());

    req.params.thinking_enabled = true;
    let ollama_on: Value =
        serde_json::to_value(WireChatRequest::from_request(BackendKind::Ollama, &req))?;
    assert_eq!(ollama_on["think"], true);
    Ok(())
}

#[test]
fn sse_parser_strips_empty_and_disabled_think_blocks_cleanly() -> TestResult {
    let mut disabled = SseParser::with_thinking(false);
    let frames = [
        "data: {\"choices\":[{\"delta\":{\"content\":\"<think>\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"\\n\\n</think>\\n\\nDirect answer\"}}]}\n\n",
        "data: [DONE]\n\n",
    ];
    let mut items = Vec::new();
    for frame in frames {
        items.extend(disabled.push_bytes(frame.as_bytes())?);
    }
    assert_eq!(
        items,
        vec![
            ParsedSseItem::ContentDelta("Direct answer".to_owned()),
            ParsedSseItem::Done,
        ]
    );

    let mut enabled_blank = SseParser::with_thinking(true);
    let blank_items = enabled_blank.push_bytes(
        b"data: {\"choices\":[{\"delta\":{\"content\":\"<think>\\n\\n</think>\\nClean\"}}]}\n\ndata: [DONE]\n\n",
    )?;
    assert_eq!(
        blank_items,
        vec![
            ParsedSseItem::ContentDelta("Clean".to_owned()),
            ParsedSseItem::Done,
        ]
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn eject_on_exit_false_keeps_child_warm_after_drop_and_cleans_up() -> TestResult {
    let launcher = ensure_mock_launcher()?;
    let model = create_dummy_gguf("keep-warm.gguf")?;
    let spec = LlamaLaunchSpec::new(&model, 4096, None)?;

    let (url, pid) = {
        let manager = LlamaServerManager::new(LlamaServerConfig {
            binary_path: launcher,
            startup_timeout: Duration::from_secs(5),
            health_poll_interval: Duration::from_millis(25),
            shutdown_timeout: Duration::from_secs(1),
            extra_args: Vec::new(),
        })?;
        assert!(manager.eject_on_exit());
        manager.set_eject_on_exit(false);
        assert!(!manager.eject_on_exit());

        let started_url = manager
            .ensure_running(spec, &CancellationToken::new())
            .await?;
        let child_pid = manager.active_pid().await.ok_or("missing child pid")?;
        manager.kill_active_on_exit();
        (started_url, child_pid)
    };

    tokio::time::sleep(Duration::from_millis(120)).await;
    let health_after_drop = reqwest::get(format!("{url}/health")).await;

    let _ = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status();

    let resp = health_after_drop?;
    assert!(resp.status().is_success());
    Ok(())
}
