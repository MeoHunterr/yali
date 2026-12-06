use tokio::sync::mpsc;
use yali_core::{
    AppCommand, BackendKind, ContextLevel, ExportFormat, ImageAttachment, ModelDescriptor,
    PendingAttachment, Role, SamplingProfile, StreamEvent, SystemPromptPreset, TextAttachment,
};

use crate::message::{
    BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent, PromptPresetChoice, SamplingChoice,
    StudioSettings, UiMessage,
};
use crate::state::AppState;

fn sample_models() -> Vec<ModelDescriptor> {
    vec![
        ModelDescriptor {
            id: "coder-text".to_owned(),
            display_name: "Qwen Coder Text".to_owned(),
            backend: BackendKind::LlamaServerLocal,
            location: "/models/coder.gguf".to_owned(),
            gguf: None,
            mmproj_path: None,
            supports_reasoning: false,
            supports_vision: false,
        },
        ModelDescriptor {
            id: "vl-local".to_owned(),
            display_name: "Qwen VL Local".to_owned(),
            backend: BackendKind::LlamaServerLocal,
            location: "/models/qwen-vl.gguf".to_owned(),
            gguf: None,
            mmproj_path: Some("/models/mmproj-qwen-vl-f16.gguf".to_owned()),
            supports_reasoning: false,
            supports_vision: true,
        },
    ]
}

fn studio_boot() -> (AppState, mpsc::Receiver<CoordinatorCommand>) {
    let (tx, rx) = mpsc::channel(64);
    let mut state = AppState::with_command_channel(tx);
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Bootstrapped(
        Box::new(BootstrapSnapshot {
            conversations: Vec::new(),
            models: sample_models(),
            offload_plans: Vec::new(),
            hardware: None,
            settings: StudioSettings {
                auto_load_last_model: true,
                last_used_model_id: Some("coder-text".to_owned()),
                ..StudioSettings::default()
            },
            downloads: Vec::new(),
            hf_token: None,
            llama_binary_available: true,
            prompt_presets: SystemPromptPreset::builtin_presets(),
            sampling_profiles: SamplingProfile::builtin_profiles(),
        }),
    )));
    (state, rx)
}

fn finish_active_turn(
    state: &mut AppState,
    rx: &mut mpsc::Receiver<CoordinatorCommand>,
    reply: &str,
) -> anyhow::Result<CoordinatorCommand> {
    let mut found = None;
    while let Ok(cmd) = rx.try_recv() {
        if matches!(cmd, CoordinatorCommand::StartChatStream { .. }) {
            found = Some(cmd);
        }
    }
    let stream_cmd = found.ok_or_else(|| anyhow::anyhow!("missing StartChatStream"))?;
    let req_id = match &stream_cmd {
        CoordinatorCommand::StartChatStream { request, .. } => request.request_id,
        _ => anyhow::bail!("unexpected command"),
    };
    let _ = state.update(UiMessage::Stream(StreamEvent::TokenDelta {
        request_id: req_id,
        delta: reply.to_owned(),
    }));
    let _ = state.update(UiMessage::Stream(StreamEvent::Completed {
        request_id: req_id,
        finish_reason: Some("stop".to_owned()),
    }));
    while rx.try_recv().is_ok() {}
    Ok(stream_cmd)
}

#[test]
fn turn_actions_edit_regenerate_fork_copy_and_export() -> anyhow::Result<()> {
    let (mut state, mut rx) = studio_boot();

    state.set_prompt_text("First question");
    let _ = state.update(UiMessage::SubmitPrompt);
    let _ = finish_active_turn(&mut state, &mut rx, "First answer")?;

    state.set_prompt_text("Second question");
    let _ = state.update(UiMessage::SubmitPrompt);
    let _ = finish_active_turn(&mut state, &mut rx, "Second answer")?;
    assert_eq!(state.active_entries.len(), 4);

    let first_asst_id = state.active_entries[1].message.id.clone();
    let _ = state.update(UiMessage::CopyMessage {
        message_id: first_asst_id.clone(),
        content: "First answer".to_owned(),
    });
    assert_eq!(
        state.studio.last_copied_message_id,
        Some(first_asst_id.clone())
    );

    let root_conv_id = state
        .active_conversation_id
        .clone()
        .ok_or_else(|| anyhow::anyhow!("missing root conversation id"))?;

    let _ = state.update(UiMessage::ForkConversationHere(first_asst_id));
    let fork_id = state
        .active_conversation_id
        .clone()
        .ok_or_else(|| anyhow::anyhow!("missing fork id"))?;
    assert_ne!(root_conv_id, fork_id);
    assert_eq!(state.active_entries.len(), 2);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::SaveConversation(_)
    ));

    let _ = state.update(UiMessage::SelectConversation(root_conv_id));
    while rx.try_recv().is_ok() {}
    assert_eq!(state.active_entries.len(), 4);

    let second_asst_id = state.active_entries[3].message.id.clone();
    let _ = state.update(UiMessage::RegenerateResponse(second_asst_id));
    let regen_cmd = finish_active_turn(&mut state, &mut rx, "Regenerated second answer")?;
    assert!(matches!(
        regen_cmd,
        CoordinatorCommand::StartChatStream {
            sync_messages: true,
            ..
        }
    ));
    assert_eq!(state.active_entries.len(), 4);
    assert_eq!(
        state.active_entries[3].message.content,
        "Regenerated second answer"
    );

    let first_user_id = state.active_entries[0].message.id.clone();
    let _ = state.update(UiMessage::BeginEditMessage(first_user_id));
    let _ = state.update(UiMessage::EditDraftChanged(
        "Edited first question".to_owned(),
    ));
    let _ = state.update(UiMessage::ConfirmEditAndRegenerate);
    let edit_cmd = finish_active_turn(&mut state, &mut rx, "Fresh branch answer")?;
    assert!(matches!(
        edit_cmd,
        CoordinatorCommand::StartChatStream {
            sync_messages: true,
            ..
        }
    ));
    assert_eq!(state.active_entries.len(), 2);
    assert_eq!(
        state.active_entries[0].message.content,
        "Edited first question"
    );
    assert_eq!(
        state.active_entries[1].message.content,
        "Fresh branch answer"
    );

    let _ = state.update(UiMessage::ExportConversation(ExportFormat::Markdown));
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::ExportConversation {
            format: ExportFormat::Markdown,
            ..
        }
    ));
    let _ = state.update(UiMessage::ExportConversation(ExportFormat::Json));
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::ExportConversation {
            format: ExportFormat::Json,
            ..
        }
    ));
    Ok(())
}

#[test]
fn presets_sampling_profiles_and_live_context_meter_transitions() -> anyhow::Result<()> {
    let (mut state, mut rx) = studio_boot();
    let _ = state.update(UiMessage::NewChat);
    while rx.try_recv().is_ok() {}

    let _ = state.update(UiMessage::ToggleInspector);
    assert!(state.layout.inspector_open);

    let coding_profile = SamplingProfile::builtin_profiles()
        .into_iter()
        .find(|p| p.name == "Coding - Precise")
        .ok_or_else(|| anyhow::anyhow!("missing Coding - Precise"))?;
    let _ = state.update(UiMessage::SelectSamplingChoice(SamplingChoice::Profile(
        coding_profile.clone(),
    )));
    assert_eq!(
        state.selected_sampling_choice(),
        SamplingChoice::Profile(coding_profile)
    );
    assert!((state.active_params().temperature - 0.15).abs() < 1e-4);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::Core(AppCommand::UpdateGenerationParams { .. })
    ));

    let _ = state.update(UiMessage::TemperatureChanged(0.42));
    let _ = state.update(UiMessage::MinPChanged(0.08));
    let _ = state.update(UiMessage::RepeatPenaltyChanged(1.15));
    let _ = state.update(UiMessage::SeedInputChanged("99".to_owned()));
    let _ = state.update(UiMessage::MaxTokensInputChanged("512".to_owned()));
    let _ = state.update(UiMessage::CtxSizeInputChanged("256".to_owned()));
    assert_eq!(state.selected_sampling_choice(), SamplingChoice::Custom);
    assert_eq!(state.active_params().seed, Some(99));
    assert_eq!(state.active_params().max_tokens, Some(512));
    assert_eq!(state.active_params().context_length, 256);

    while rx.try_recv().is_ok() {}
    let _ = state.update(UiMessage::ProfileNameChanged("My Custom Tuned".to_owned()));
    let _ = state.update(UiMessage::SaveSamplingProfile);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::UpsertSamplingProfile(_)
    ));

    let preset = SystemPromptPreset::builtin_presets()
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("missing builtin preset"))?;
    let _ = state.update(UiMessage::SelectPromptPreset(PromptPresetChoice::Preset(
        preset.clone(),
    )));
    assert_eq!(
        state.active_params().system_prompt.as_deref(),
        Some(preset.content.as_str())
    );

    let _ = state.update(UiMessage::SelectPromptPreset(PromptPresetChoice::None));
    state.set_prompt_text("short");
    assert_eq!(state.context_meter().level, ContextLevel::Normal);

    state.set_prompt_text(&"a".repeat(760));
    assert_eq!(state.context_meter().level, ContextLevel::Warning);

    state.set_prompt_text(&"a".repeat(1000));
    assert_eq!(state.context_meter().level, ContextLevel::Critical);
    Ok(())
}

#[test]
fn code_snippet_and_vision_image_attachments_flow() -> anyhow::Result<()> {
    let (mut state, mut rx) = studio_boot();

    let _ = state.update(UiMessage::ToggleAttachBar);
    let _ = state.update(UiMessage::AttachPathChanged("/tmp/diagram.png".to_owned()));
    let _ = state.update(UiMessage::RequestAttachFile);
    assert!(
        state
            .toast_for_active_view()
            .is_some_and(|t| t.message.contains("Vision"))
    );

    let code_att = PendingAttachment::Text(TextAttachment::from_utf8(
        "engine.rs",
        "pub fn tick() {}\n",
    )?);
    let temp_att = PendingAttachment::Text(TextAttachment::from_utf8("drop_me.txt", "temp")?);
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::AttachmentLoaded(
        code_att,
    )));
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::AttachmentLoaded(
        temp_att,
    )));
    assert_eq!(state.studio.pending_attachments.len(), 2);
    let _ = state.update(UiMessage::RemoveAttachment(1));
    assert_eq!(state.studio.pending_attachments.len(), 1);

    state.set_prompt_text("Audit this module");
    let _ = state.update(UiMessage::SubmitPrompt);
    let cmd = finish_active_turn(&mut state, &mut rx, "Looks clean.")?;
    if let CoordinatorCommand::StartChatStream { request, .. } = cmd {
        assert_eq!(request.messages[0].role, Role::User);
        assert!(
            request.messages[0]
                .content
                .contains("### File: `engine.rs`")
        );
        assert!(
            request.messages[0]
                .content
                .contains("```rust\npub fn tick() {}")
        );
        assert!(request.messages[0].images.is_empty());
    } else {
        anyhow::bail!("expected StartChatStream");
    }

    let _ = state.update(UiMessage::UseModelInChat("vl-local".to_owned()));
    while rx.try_recv().is_ok() {}
    assert!(state.active_model_supports_vision());

    let img_att =
        PendingAttachment::Image(ImageAttachment::from_bytes("frame.webp", b"RIFF1234WEBP")?);
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::AttachmentLoaded(
        img_att,
    )));
    state.set_prompt_text("What is in this frame?");
    let _ = state.update(UiMessage::SubmitPrompt);
    let vl_cmd = finish_active_turn(&mut state, &mut rx, "A render graph.")?;
    if let CoordinatorCommand::StartChatStream { request, .. } = vl_cmd {
        let last_user = request
            .messages
            .last()
            .ok_or_else(|| anyhow::anyhow!("missing user message"))?;
        assert_eq!(last_user.images.len(), 1);
        assert_eq!(last_user.images[0].mime_type, "image/webp");
    } else {
        anyhow::bail!("expected StartChatStream");
    }

    let _ = state.update(UiMessage::SetVisionEnabled(false));
    assert!(!state.active_vision_enabled());
    let _ = state.update(UiMessage::AttachPathChanged("/tmp/blocked.png".to_owned()));
    let _ = state.update(UiMessage::RequestAttachFile);
    assert!(
        state
            .toast_for_active_view()
            .is_some_and(|t| t.message.contains("Vision is turned OFF"))
    );

    let _ = state.update(UiMessage::SetThinkingEnabled(true));
    assert!(state.active_params().thinking_enabled);
    let _ = state.update(UiMessage::ToggleModelReasoning {
        model_id: "coder-text".to_owned(),
        enabled: true,
    });
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::PathPicked {
        target: crate::message::FilePickerTarget::ModelMmproj {
            model_id: "coder-text".to_owned(),
        },
        path: "/models/mmproj-coder.gguf".to_owned(),
    }));
    let coder = state
        .models
        .iter()
        .find(|m| m.id == "coder-text")
        .ok_or_else(|| anyhow::anyhow!("missing coder-text"))?;
    assert!(coder.supports_reasoning);
    assert!(coder.is_vision_capable());
    let _ = state.update(UiMessage::ClearModelMmproj("coder-text".to_owned()));
    let cleared = state
        .models
        .iter()
        .find(|m| m.id == "coder-text")
        .ok_or_else(|| anyhow::anyhow!("missing coder-text"))?;
    assert_eq!(cleared.mmproj_path, None);
    assert!(!cleared.supports_vision);
    Ok(())
}
