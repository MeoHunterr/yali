use iced::widget::markdown;
use tokio::sync::mpsc;
use yali_core::{
    AppCommand, BackendKind, GgufMetadata, GpuDevice, GpuVendor, HardwareProfile, ModelDescriptor,
    OffloadPlan, Role, StreamEvent, UsageStats,
};

use crate::message::{
    BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent, StudioSettings, UiMessage,
};
use crate::state::AppState;

pub(crate) fn sample_gguf_model() -> ModelDescriptor {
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

pub(crate) fn sample_hardware(free_vram_gib: u64) -> HardwareProfile {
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

pub(crate) fn booted_state() -> (AppState, mpsc::UnboundedReceiver<CoordinatorCommand>) {
    let (tx, rx) = mpsc::unbounded_channel();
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
            mmproj_sizes: Vec::new(),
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
            storage_warning: None,
        }),
    )));
    (state, rx)
}

pub(crate) fn extract_stream_request_id(
    rx: &mut mpsc::UnboundedReceiver<CoordinatorCommand>,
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
            ttft_ms: None,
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
fn streams_and_toggles_reasoning_blocks_with_auto_collapse() -> anyhow::Result<()> {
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
    assert!(state.active_entries[1].reasoning_expanded);
    assert!(
        state
            .active_stream
            .as_ref()
            .is_some_and(|s| s.reasoning_expanded)
    );

    let _ = state.update(UiMessage::Stream(StreamEvent::TokenDelta {
        request_id,
        delta: "Final answer.".to_owned(),
    }));
    assert!(
        !state.active_entries[1].reasoning_expanded,
        "reasoning must auto-collapse once final answer tokens arrive"
    );

    let asst_id = state.active_entries[1].message.id.clone();
    let _ = state.update(UiMessage::ToggleReasoning(asst_id.clone()));
    assert!(state.active_entries[1].reasoning_expanded);
    let _ = state.update(UiMessage::Stream(StreamEvent::TokenDelta {
        request_id,
        delta: " More text.".to_owned(),
    }));
    assert!(
        state.active_entries[1].reasoning_expanded,
        "manual user toggle must stay open during subsequent deltas"
    );

    let _ = state.update(UiMessage::Stream(StreamEvent::Completed {
        request_id,
        finish_reason: Some("stop".to_owned()),
    }));
    let asst = &state.active_entries[1];
    assert_eq!(
        asst.message.reasoning_content.as_deref(),
        Some("Plan signature first. Emit minimal fn.")
    );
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
    let request_id = extract_stream_request_id(&mut rx)?;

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
