use iced::widget::markdown;
use tokio::sync::mpsc;
use yali_core::{
    AppCommand, BackendKind, CoreError, GgufMetadata, GpuDevice, GpuVendor, HardwareProfile,
    ModelDescriptor, OffloadPlan, Role, StreamEvent, UsageStats,
};

use crate::message::{
    ActiveView, BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent, FilePickerTarget,
    RemoteBackendOption, StudioSettings, ToastKind, UiMessage,
};
use crate::state::AppState;

fn sample_gguf_model() -> ModelDescriptor {
    ModelDescriptor {
        id: "llama3-8b-q4".to_owned(),
        display_name: "Llama 3 8B Q4_K_M".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: "/models/llama3-8b-q4.gguf".to_owned(),
        gguf: Some(GgufMetadata {
            architecture: "llama".to_owned(),
            parameter_count: 8_030_000_000,
            quantization: "Q4_K_M".to_owned(),
            block_count: 32,
            context_length: 4096,
            file_size_bytes: 4 * 1024 * 1024 * 1024,
            kv_head_count: None,
            kv_key_length: None,
            kv_value_length: None,
        }),
        mmproj_path: None,
        supports_reasoning: true,
        supports_vision: false,
    }
}

fn sample_hardware(free_vram_gib: u64) -> HardwareProfile {
    let total_vram = free_vram_gib.max(1) * 1024 * 1024 * 1024;
    HardwareProfile {
        total_system_ram_bytes: 32 * 1024 * 1024 * 1024,
        available_system_ram_bytes: 20 * 1024 * 1024 * 1024,
        cpu_cores: 16,
        gpus: vec![GpuDevice {
            index: 0,
            name: "NVIDIA RTX 4090".to_owned(),
            vendor: GpuVendor::Nvidia,
            total_vram_bytes: total_vram,
            free_vram_bytes: free_vram_gib * 1024 * 1024 * 1024,
        }],
    }
}

fn booted_state() -> (AppState, mpsc::Receiver<CoordinatorCommand>) {
    let (tx, rx) = mpsc::channel(64);
    let mut state = AppState::with_command_channel(tx);
    let model = sample_gguf_model();
    let plan = OffloadPlan {
        n_gpu_layers: 32,
        total_layers: 32,
        estimated_vram_bytes: 4_600_000_000,
        fits_entirely_in_vram: true,
    };
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Bootstrapped(
        Box::new(BootstrapSnapshot {
            conversations: Vec::new(),
            models: vec![model.clone()],
            offload_plans: vec![(model.id, plan)],
            hardware: Some(sample_hardware(16)),
            settings: StudioSettings {
                auto_load_last_model: true,
                last_used_model_id: Some("llama3-8b-q4".to_owned()),
                ..StudioSettings::default()
            },
            downloads: Vec::new(),
            hf_token: None,
            llama_binary_available: true,
            prompt_presets: Vec::new(),
            sampling_profiles: Vec::new(),
        }),
    )));
    (state, rx)
}

#[test]
fn creates_searches_and_deletes_conversations() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_state();

    let _ = state.update(UiMessage::NewChat);
    let first_id = state
        .active_conversation_id
        .clone()
        .ok_or_else(|| anyhow::anyhow!("missing first conversation id"))?;
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::SaveConversation(_)
    ));

    state.set_prompt_text("Rust borrow checker tips");
    let _ = state.update(UiMessage::SubmitPrompt);
    let _ = state.update(UiMessage::CancelStream);

    let _ = state.update(UiMessage::NewChat);
    let second_id = state
        .active_conversation_id
        .clone()
        .ok_or_else(|| anyhow::anyhow!("missing second conversation id"))?;
    assert_ne!(first_id, second_id);
    assert_eq!(state.conversations.len(), 2);

    let _ = state.update(UiMessage::SearchChanged("borrow".to_owned()));
    assert_eq!(state.visible_conversations().len(), 1);
    assert_eq!(state.visible_conversations()[0].id, first_id);

    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::SearchCompleted {
        query: "borrow".to_owned(),
        matching_ids: vec![first_id.clone()],
    }));
    assert_eq!(state.visible_conversations().len(), 1);

    let _ = state.update(UiMessage::SearchChanged(String::new()));
    assert_eq!(state.visible_conversations().len(), 2);

    let _ = state.update(UiMessage::DeleteConversation(second_id.clone()));
    assert_eq!(state.conversations.len(), 1);
    assert_eq!(state.active_conversation_id, Some(first_id));
    Ok(())
}

fn extract_stream_request_id(
    rx: &mut mpsc::Receiver<CoordinatorCommand>,
) -> anyhow::Result<yali_core::RequestId> {
    while let Ok(cmd) = rx.try_recv() {
        if let CoordinatorCommand::StartChatStream { request, .. } = cmd {
            assert!(request.validate().is_ok());
            return Ok(request.request_id);
        }
    }
    anyhow::bail!("missing StartChatStream command")
}

#[test]
fn streams_tokens_and_markdown_incrementally() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_state();
    state.set_prompt_text("Show a Rust function");
    let _ = state.update(UiMessage::SubmitPrompt);
    let request_id = extract_stream_request_id(&mut rx)?;

    let _ = state.update(UiMessage::Stream(StreamEvent::TokenDelta {
        request_id,
        delta: "Here is the snippet:\n\n```rust\n".to_owned(),
    }));
    let _ = state.update(UiMessage::Stream(StreamEvent::TokenDelta {
        request_id,
        delta: "fn greet() -> &'static str { \"hi\" }\n```\n".to_owned(),
    }));
    let _ = state.update(UiMessage::Stream(StreamEvent::UsageStats {
        request_id,
        stats: UsageStats {
            prompt_tokens: 18,
            completion_tokens: 24,
            tokens_per_second: 64.5,
            elapsed_ms: 372,
        },
    }));
    let _ = state.update(UiMessage::Stream(StreamEvent::Completed {
        request_id,
        finish_reason: Some("stop".to_owned()),
    }));

    assert!(!state.is_streaming());
    assert_eq!(state.active_entries.len(), 2);
    let asst = &state.active_entries[1];
    assert_eq!(asst.message.role, Role::Assistant);
    assert!(
        asst.markdown
            .items()
            .iter()
            .any(|item| matches!(item, markdown::Item::CodeBlock { .. }))
    );
    let metrics = asst
        .message
        .metrics
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("missing completion metrics"))?;
    assert_eq!(metrics.completion_tokens, 24);
    assert!((metrics.tokens_per_second - 64.5).abs() < f64::EPSILON);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::PersistMessage(_)
    ));
    Ok(())
}

#[test]
fn streams_and_toggles_reasoning_blocks() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_state();
    state.set_prompt_text("Solve step by step");
    let _ = state.update(UiMessage::SubmitPrompt);
    let request_id = extract_stream_request_id(&mut rx)?;

    let _ = state.update(UiMessage::Stream(StreamEvent::ReasoningDelta {
        request_id,
        delta: "Plan signature first. ".to_owned(),
    }));
    let _ = state.update(UiMessage::Stream(StreamEvent::ReasoningDelta {
        request_id,
        delta: "Emit minimal fn.".to_owned(),
    }));
    let _ = state.update(UiMessage::Stream(StreamEvent::Completed {
        request_id,
        finish_reason: Some("stop".to_owned()),
    }));

    let asst = &state.active_entries[1];
    assert_eq!(
        asst.message.reasoning_content.as_deref(),
        Some("Plan signature first. Emit minimal fn.")
    );
    assert!(asst.reasoning_expanded);
    let asst_id = asst.message.id.clone();
    let _ = state.update(UiMessage::ToggleReasoning(asst_id));
    assert!(!state.active_entries[1].reasoning_expanded);
    Ok(())
}

#[test]
fn cancels_active_streams_cleanly() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_state();
    state.set_prompt_text("Explain Vulkan pipelines");
    let _ = state.update(UiMessage::SubmitPrompt);
    while rx.try_recv().is_ok() {}

    assert!(state.is_streaming());
    let _ = state.update(UiMessage::CancelStream);
    assert!(!state.is_streaming());
    assert_eq!(state.active_entries.len(), 1);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::Core(AppCommand::CancelGeneration { .. })
    ));

    state.set_prompt_text("Second prompt with partial output");
    let _ = state.update(UiMessage::SubmitPrompt);
    let mut active_req = None;
    while let Ok(cmd) = rx.try_recv() {
        if let CoordinatorCommand::StartChatStream { request, .. } = cmd {
            active_req = Some(request.request_id);
        }
    }
    let request_id = active_req.ok_or_else(|| anyhow::anyhow!("missing request id"))?;

    let _ = state.update(UiMessage::Stream(StreamEvent::TokenDelta {
        request_id,
        delta: "Partial answer".to_owned(),
    }));
    let _ = state.update(UiMessage::CancelStream);
    assert!(!state.is_streaming());
    assert_eq!(state.active_entries.len(), 3);
    assert_eq!(state.active_entries[2].message.content, "Partial answer");
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::Core(AppCommand::CancelGeneration { .. })
    ));
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::PersistMessage(_)
    ));
    Ok(())
}

#[test]
fn updates_offload_sliders_and_validates_vram_fit() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_state();
    let model_id = "llama3-8b-q4".to_owned();

    let _ = state.update(UiMessage::ModelGpuLayersChanged {
        model_id: model_id.clone(),
        n_gpu_layers: 0,
    });
    let zero_plan = state
        .offload_plans
        .get(&model_id)
        .copied()
        .ok_or_else(|| anyhow::anyhow!("missing zero offload plan"))?;
    assert_eq!(zero_plan.n_gpu_layers, 0);
    assert_eq!(zero_plan.estimated_vram_bytes, 0);
    assert!(!zero_plan.fits_entirely_in_vram);
    assert!(zero_plan.validate().is_ok());

    let _ = state.update(UiMessage::ModelGpuLayersChanged {
        model_id: model_id.clone(),
        n_gpu_layers: 16,
    });
    let half_plan = state
        .offload_plans
        .get(&model_id)
        .copied()
        .ok_or_else(|| anyhow::anyhow!("missing partial offload plan"))?;
    assert_eq!(half_plan.n_gpu_layers, 16);
    assert!(half_plan.estimated_vram_bytes > 0);
    assert!(!half_plan.fits_entirely_in_vram);
    assert!(half_plan.validate().is_ok());

    let _ = state.update(UiMessage::ModelGpuLayersChanged {
        model_id: model_id.clone(),
        n_gpu_layers: 99,
    });
    let full_plan = state
        .offload_plans
        .get(&model_id)
        .copied()
        .ok_or_else(|| anyhow::anyhow!("missing full offload plan"))?;
    assert_eq!(full_plan.n_gpu_layers, 33);
    assert!(full_plan.fits_entirely_in_vram);
    assert!(full_plan.validate().is_ok());

    let _ = state.update(UiMessage::CommitModelGpuLayers(model_id));
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::SaveOffloadPlan { .. }
    ));
    Ok(())
}

#[test]
fn handles_backend_failure_events_and_settings_dispatch() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_state();
    state.set_prompt_text("Trigger backend error");
    let _ = state.update(UiMessage::SubmitPrompt);

    let mut req_id = None;
    while let Ok(cmd) = rx.try_recv() {
        if let CoordinatorCommand::StartChatStream { request, .. } = cmd {
            req_id = Some(request.request_id);
        }
    }
    let request_id = req_id.ok_or_else(|| anyhow::anyhow!("missing request id"))?;

    let _ = state.update(UiMessage::Stream(StreamEvent::Failed {
        request_id,
        error: CoreError::Backend {
            kind: BackendKind::Ollama,
            message: "connection refused".to_owned(),
        },
    }));
    assert!(!state.is_streaming());
    assert_eq!(state.active_entries.len(), 1);
    assert!(
        state
            .toast_for_active_view()
            .is_some_and(|t| t.kind == ToastKind::Error && t.message.contains("connection refused"))
    );

    let _ = state.update(UiMessage::SwitchView(ActiveView::Settings));
    assert!(state.toast_for_active_view().is_none());

    let _ = state.update(UiMessage::RemoteBackendSelected(RemoteBackendOption(
        BackendKind::OpenAiCompatible,
    )));
    let _ = state.update(UiMessage::RemoteUrlInputChanged(
        "http://127.0.0.1:8080/v1".to_owned(),
    ));
    let _ = state.update(UiMessage::RemoteModelIdInputChanged(
        "qwen2.5-coder".to_owned(),
    ));
    let _ = state.update(UiMessage::SaveRemoteEndpoint);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::SaveRemoteEndpoint {
            backend: BackendKind::OpenAiCompatible,
            ..
        }
    ));
    Ok(())
}

#[test]
fn toast_dismiss_and_gguf_picker_autofill_stem() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_state();
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Error(
        "temporary error".to_owned(),
    )));
    assert!(state.toast_for_active_view().is_some());
    let _ = state.update(UiMessage::DismissBanner);
    assert!(state.toast_for_active_view().is_none());

    let _ = state.update(UiMessage::OpenFilePicker(FilePickerTarget::GgufModel));
    let picked_cmd = rx.try_recv()?;
    assert!(matches!(
        picked_cmd,
        CoordinatorCommand::OpenFilePicker { .. }
    ));
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::PathPicked {
        target: FilePickerTarget::GgufModel,
        path: "/models/Qwen2.5-7B-Q4_K_M.gguf".to_owned(),
    }));
    assert_eq!(state.gguf_path_input, "/models/Qwen2.5-7B-Q4_K_M.gguf");
    assert_eq!(state.gguf_name_input, "Qwen2.5-7B-Q4_K_M");
    Ok(())
}
