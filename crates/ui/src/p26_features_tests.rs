#![allow(clippy::too_many_lines)]

use yali_core::{
    ApiServerStatus, BackendKind, GgufMetadata, GpuDevice, GpuVendor, HardwareProfile,
    KvCacheQuant, ModelDescriptor, PendingAttachment, TextAttachment,
};

use crate::coordinator_studio::load_attachment_from_disk;
use crate::message::{
    BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent, ServerSnippetTab, StudioSettings,
    UiMessage,
};
use crate::server_snippets::render_server_snippet;
use crate::state::AppState;
use crate::studio_state_tests::studio_boot;

#[test]
fn vram_saver_controls_auto_enable_flash_attn_and_scale_live_vram() -> anyhow::Result<()> {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut state = AppState::with_command_channel(tx);
    let gguf = GgufMetadata {
        architecture: "qwen2".to_owned(),
        parameter_count: 7_600_000_000,
        quantization: "Q4_K_M".to_owned(),
        block_count: 28,
        context_length: 32_768,
        file_size_bytes: 4_500 * 1024 * 1024,
        kv_head_count: Some(4),
        kv_key_length: Some(128),
        kv_value_length: Some(128),
    };
    let model = ModelDescriptor {
        id: "qwen-7b".to_owned(),
        display_name: "Qwen 7B".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: "/models/qwen-7b.gguf".to_owned(),
        gguf: Some(gguf),
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: false,
    };
    let hw = HardwareProfile {
        total_system_ram_bytes: 32 * 1024 * 1024 * 1024,
        available_system_ram_bytes: 24 * 1024 * 1024 * 1024,
        cpu_cores: 16,
        gpus: vec![GpuDevice {
            index: 0,
            name: "RTX 3070".to_owned(),
            vendor: GpuVendor::Nvidia,
            total_vram_bytes: 8 * 1024 * 1024 * 1024,
            free_vram_bytes: 8 * 1024 * 1024 * 1024,
        }],
    };
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Bootstrapped(
        Box::new(BootstrapSnapshot {
            conversations: Vec::new(),
            models: vec![model],
            offload_plans: Vec::new(),
            mmproj_sizes: Vec::new(),
            hardware: Some(hw),
            settings: StudioSettings {
                active_model_id: Some("qwen-7b".to_owned()),
                auto_load_last_model: true,
                ..StudioSettings::default()
            },
            downloads: Vec::new(),
            hf_token: None,
            llama_binary_available: true,
            prompt_presets: Vec::new(),
            sampling_profiles: Vec::new(),
            storage_warning: None,
        }),
    )));

    let _ = state.update(UiMessage::CtxSizeSliderChanged(16_384));
    let (f16_plan, f16_savings) = state
        .active_model_vram_estimate()
        .ok_or_else(|| anyhow::anyhow!("missing estimate"))?;
    assert_eq!(f16_savings, 0);

    let _ = state.update(UiMessage::SetFlashAttention(false));
    assert!(!state.active_params().flash_attention);

    // Selecting Q8_0 must auto-enable Flash Attention and shrink estimated VRAM.
    let _ = state.update(UiMessage::SetKvCacheQuant(KvCacheQuant::Q8_0));
    assert!(state.active_params().flash_attention);
    assert_eq!(state.active_params().kv_cache_quant, KvCacheQuant::Q8_0);
    let (q8_plan, q8_savings) = state
        .active_model_vram_estimate()
        .ok_or_else(|| anyhow::anyhow!("missing q8 estimate"))?;
    assert!(q8_plan.estimated_vram_bytes < f16_plan.estimated_vram_bytes);
    assert!(q8_savings > 0);

    let _ = state.update(UiMessage::SetKvCacheQuant(KvCacheQuant::Q4_0));
    let (q4_plan, q4_savings) = state
        .active_model_vram_estimate()
        .ok_or_else(|| anyhow::anyhow!("missing q4 estimate"))?;
    assert!(q4_plan.estimated_vram_bytes < q8_plan.estimated_vram_bytes);
    assert!(q4_savings > q8_savings);

    // Turning Flash Attention OFF resets quantized KV cache back to FP16.
    let _ = state.update(UiMessage::SetFlashAttention(false));
    assert!(!state.active_params().flash_attention);
    assert_eq!(state.active_params().kv_cache_quant, KvCacheQuant::F16);
    Ok(())
}

#[test]
fn large_document_triggers_bm25_stream_and_applies_retrieval_badge() -> anyhow::Result<()> {
    let (mut state, mut rx) = studio_boot();
    let large_body =
        "Section data about Vulkan command buffers and memory barriers.\n\n".repeat(300);
    let large_att = PendingAttachment::Text(TextAttachment::from_utf8("spec.pdf", large_body)?);
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::AttachmentLoaded(
        large_att,
    )));
    let meter = state.context_meter();
    assert!(meter.estimated_tokens < state.active_params().context_length);

    state.set_prompt_text("What are the memory barriers?");
    let _ = state.update(UiMessage::SubmitPrompt);

    let mut saw_docs_cmd = None;
    while let Ok(cmd) = rx.try_recv() {
        if let CoordinatorCommand::StartChatStreamWithDocs {
            conversation,
            user_message_id,
            documents,
            ..
        } = cmd
        {
            saw_docs_cmd = Some((conversation.id, user_message_id, documents.len()));
        }
    }
    let (conv_id, msg_id, doc_count) =
        saw_docs_cmd.ok_or_else(|| anyhow::anyhow!("expected StartChatStreamWithDocs"))?;
    assert_eq!(doc_count, 1);

    let _ = state.update(UiMessage::Coordinator(
        CoordinatorEvent::MessageRetrievalApplied {
            conversation_id: conv_id,
            message_id: msg_id.clone(),
            content: "<document name=\"spec.pdf\" retrieved=\"3\" total_sections=\"12\">\n```text\nok\n```\n</document>\n\nWhat are the memory barriers?".to_owned(),
            badges: vec!["Retrieved 3 relevant sections from spec.pdf".to_owned()],
        },
    ));
    let entry = state
        .active_entries
        .iter()
        .find(|e| e.message.id == msg_id)
        .ok_or_else(|| anyhow::anyhow!("missing user entry"))?;
    assert_eq!(
        entry.retrieval_badges,
        vec!["Retrieved 3 relevant sections from spec.pdf".to_owned()]
    );
    Ok(())
}

#[test]
fn server_developer_kit_generates_keys_renders_snippets_and_triggers_test_ping()
-> anyhow::Result<()> {
    let (mut state, mut rx) = studio_boot();
    let _ = state.update(UiMessage::GenerateServerApiKey);
    assert!(matches!(
        rx.try_recv(),
        Ok(CoordinatorCommand::GenerateServerApiKey)
    ));
    let _ = state.update(UiMessage::Coordinator(
        CoordinatorEvent::ServerApiKeyGenerated("sk-yali-0123456789abcdef".to_owned()),
    ));
    assert_eq!(state.server.api_key_input, "sk-yali-0123456789abcdef");

    let masked = render_server_snippet(
        ServerSnippetTab::Curl,
        11435,
        "coder-text",
        Some("sk-yali-0123456789abcdef"),
        true,
    );
    assert!(masked.contains("sk-yali-••••••••"));
    assert!(!masked.contains("0123456789abcdef"));

    let raw_py = render_server_snippet(
        ServerSnippetTab::Python,
        11435,
        "coder-text",
        Some("sk-yali-0123456789abcdef"),
        false,
    );
    assert!(raw_py.contains("sk-yali-0123456789abcdef"));
    assert!(raw_py.contains("model=\"coder-text\""));

    let ts = render_server_snippet(
        ServerSnippetTab::TypeScript,
        11435,
        "coder-text",
        None,
        true,
    );
    assert!(ts.contains("import OpenAI from \"openai\""));
    let env = render_server_snippet(
        ServerSnippetTab::OpenCodeEnv,
        11435,
        "coder-text",
        None,
        true,
    );
    assert_eq!(
        ServerSnippetTab::OpenCodeEnv.label(),
        "OpenCode / OpenAI env"
    );
    assert!(env.contains("OPENAI_BASE_URL='http://127.0.0.1:11435/v1'"));
    assert!(env.contains("OPENAI_MODEL='coder-text'"));
    assert!(!env.contains("ANTHROPIC_BASE_URL"));
    assert!(!env.contains("ANTHROPIC_API_KEY"));

    let injected_curl = render_server_snippet(
        ServerSnippetTab::Curl,
        11435,
        "$(id)`whoami`model",
        Some("sk-$(touch /tmp/pwn)`id`"),
        false,
    );
    assert!(!injected_curl.contains('$'));
    assert!(!injected_curl.contains('`'));
    assert!(injected_curl.contains("'http://127.0.0.1:11435/v1/chat/completions'"));

    let injected_env = render_server_snippet(
        ServerSnippetTab::OpenCodeEnv,
        11435,
        "$(id)`whoami`model",
        Some("sk-$(id)`uname`"),
        true,
    );
    assert!(!injected_env.contains('$'));
    assert!(!injected_env.contains('`'));

    assert!(matches!(
        crate::parse_cli_args(["yali", "--version"]),
        crate::CliAction::PrintStdout(ref s) if s.starts_with("yali ")
    ));
    assert!(matches!(
        crate::parse_cli_args(["yali", "--help"]),
        crate::CliAction::PrintStdout(ref s) if s.contains("--version")
    ));
    assert!(matches!(
        crate::parse_cli_args(["yali", "--unknown-flag"]),
        crate::CliAction::ErrorExit(ref s) if s.contains("--help")
    ));
    assert!(matches!(
        crate::parse_cli_args(["yali", "--version", "--unknown-flag"]),
        crate::CliAction::ErrorExit(ref s) if s.contains("--unknown-flag")
    ));
    assert!(matches!(
        crate::parse_cli_args(["yali", "--help", "extra"]),
        crate::CliAction::ErrorExit(ref s) if s.contains("extra")
    ));
    assert_eq!(
        crate::parse_cli_args(["yali"]),
        crate::CliAction::RunGui { open_gguf: None }
    );
    assert_eq!(
        crate::parse_cli_args(["yali", r"C:\Models\Qwen3-8B.GGUF"]),
        crate::CliAction::RunGui {
            open_gguf: Some(r"C:\Models\Qwen3-8B.GGUF".to_owned())
        }
    );
    assert!(matches!(
        crate::parse_cli_args(["yali", "not-a-model.txt"]),
        crate::CliAction::ErrorExit(_)
    ));
    assert!(matches!(
        crate::parse_cli_args(["yali", "--sneaky.gguf"]),
        crate::CliAction::ErrorExit(_)
    ));
    assert!(matches!(
        crate::parse_cli_args(["yali", "a.gguf", "b.gguf"]),
        crate::CliAction::ErrorExit(_)
    ));

    let _ = state.update(UiMessage::Coordinator(
        CoordinatorEvent::ApiServerStatusChanged {
            status: ApiServerStatus {
                running: true,
                bind_addr: Some("127.0.0.1:11435".to_owned()),
                port: 11435,
                enable_cors: false,
                require_api_key: true,
            },
            notice: None,
        },
    ));
    let _ = state.update(UiMessage::SendServerTestRequest);
    assert!(state.server.test_in_flight);
    let mut sent_ping = false;
    while let Ok(cmd) = rx.try_recv() {
        if let CoordinatorCommand::SendServerTestRequest { model_id } = cmd {
            assert_eq!(model_id, "coder-text");
            sent_ping = true;
        }
    }
    assert!(sent_ping);

    let _ = state.update(UiMessage::Coordinator(
        CoordinatorEvent::ServerTestCompleted {
            status: 200,
            latency_ms: 88,
            preview: Some("OK".to_owned()),
            error: None,
        },
    ));
    assert!(!state.server.test_in_flight);
    assert!(
        state
            .server
            .last_test_summary
            .as_ref()
            .is_some_and(|(ok, s)| *ok && s.contains("HTTP 200") && s.contains("88 ms"))
    );
    Ok(())
}

#[tokio::test]
async fn attachment_loader_extracts_pdf_and_rejects_bad_magic_and_symlinks() -> anyhow::Result<()> {
    let dir = std::env::temp_dir().join(format!("yali-p26-att-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;

    let valid_pdf = dir.join("ok.pdf");
    std::fs::write(
        &valid_pdf,
        b"%PDF-1.4\n1 0 obj\n<< /Length 36 >>\nstream\nBT\n(Hello from Yali PDF) Tj\nET\nendstream\nendobj\n%%EOF\n",
    )?;
    let loaded = load_attachment_from_disk(&valid_pdf)
        .await
        .map_err(anyhow::Error::msg)?;
    match loaded {
        PendingAttachment::Text(t) => {
            assert_eq!(t.filename, "ok.pdf");
            assert!(t.content.contains("Hello from Yali PDF"));
        }
        PendingAttachment::Image(_) => anyhow::bail!("expected text attachment"),
    }

    let bad_pdf = dir.join("fake.pdf");
    std::fs::write(&bad_pdf, b"plain text pretending to be pdf")?;
    assert!(load_attachment_from_disk(&bad_pdf).await.is_err());

    #[cfg(unix)]
    {
        let link = dir.join("symlink.pdf");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&valid_pdf, &link)?;
        assert!(load_attachment_from_disk(&link).await.is_err());
    }

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn cli_open_gguf_prefills_and_dispatches_register_after_bootstrap() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut state = AppState::with_command_channel(tx);
    state.set_pending_open_gguf(r"C:\Models\Qwen3-8B.gguf".to_owned());
    assert_eq!(state.active_view, crate::message::ActiveView::Library);
    assert_eq!(state.gguf_path_input, r"C:\Models\Qwen3-8B.gguf");
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Bootstrapped(
        Box::new(BootstrapSnapshot {
            conversations: Vec::new(),
            models: Vec::new(),
            offload_plans: Vec::new(),
            mmproj_sizes: Vec::new(),
            hardware: None,
            settings: StudioSettings::default(),
            downloads: Vec::new(),
            hf_token: None,
            llama_binary_available: false,
            prompt_presets: Vec::new(),
            sampling_profiles: Vec::new(),
            storage_warning: None,
        }),
    )));
    let dispatched = rx.try_recv().ok();
    assert!(matches!(
        dispatched,
        Some(CoordinatorCommand::RegisterGguf { ref path, .. })
            if path == r"C:\Models\Qwen3-8B.gguf"
    ));
}
