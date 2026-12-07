#![allow(clippy::too_many_lines)]

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::StreamExt;
use yali::coordinator::CoordinatorHandle;
use yali::message::{CoordinatorCommand, CoordinatorEvent, UiMessage};
use yali_core::{
    BackendKind, BoxFuture, CancellationToken, ChatMessage, Conversation, ConversationId,
    CoreError, EventSink, ExportFormat, GenerationParams, InferenceProvider, InferenceRequest,
    MessageId, ModelDescriptor, PendingAttachment, RequestId, Role, SamplingProfile, StreamEvent,
    SystemPromptPreset,
};
use yali_storage::SqliteRepository;

struct StaticReplyProvider;

impl InferenceProvider for StaticReplyProvider {
    fn kind(&self) -> BackendKind {
        BackendKind::OpenAiCompatible
    }

    fn health_check(&self) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async { Ok(()) })
    }

    fn list_models(&self) -> BoxFuture<'_, Result<Vec<ModelDescriptor>, CoreError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn stream_chat(
        &self,
        request: InferenceRequest,
        sink: Arc<dyn EventSink>,
        _cancel: CancellationToken,
    ) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async move {
            request.validate()?;
            sink.send(StreamEvent::TokenDelta {
                request_id: request.request_id,
                delta: "Edited branch reply.".to_owned(),
            })
            .await?;
            sink.send(StreamEvent::Completed {
                request_id: request.request_id,
                finish_reason: Some("stop".to_owned()),
            })
            .await
        })
    }
}

async fn next_coordinator_event(
    handle: &mut CoordinatorHandle,
) -> anyhow::Result<CoordinatorEvent> {
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(2), handle.events_rx.next())
            .await?
            .ok_or_else(|| anyhow::anyhow!("coordinator event stream closed"))?;
        if let UiMessage::Coordinator(ev) = msg {
            return Ok(ev);
        }
    }
}

#[tokio::test]
async fn coordinator_loads_attachments_syncs_truncated_turns_presets_and_exports()
-> anyhow::Result<()> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let scratch_dir =
        std::env::temp_dir().join(format!("yali_studio_e2e_{}_{stamp}", std::process::id()));
    std::fs::create_dir_all(&scratch_dir)?;
    let code_path = scratch_dir.join("shader.rs");
    let png_path = scratch_dir.join("preview.png");
    std::fs::write(&code_path, "pub fn dispatch_wgsl() {}\n")?;
    std::fs::write(
        &png_path,
        [0x89_u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
    )?;

    let repo = SqliteRepository::open_in_memory()?;
    let model = ModelDescriptor {
        id: "qwen2.5-vl".to_owned(),
        display_name: "Qwen 2.5 VL".to_owned(),
        backend: BackendKind::OpenAiCompatible,
        location: "http://127.0.0.1:8080/v1".to_owned(),
        gguf: None,
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: true,
    };
    repo.upsert_model(&model).await?;

    let conv_id = ConversationId::new("conv-branch-e2e")?;
    let initial_conv = Conversation {
        id: conv_id.clone(),
        title: "Studio Pipeline".to_owned(),
        model_id: Some(model.id.clone()),
        params: GenerationParams::default(),
        messages: vec![
            ChatMessage {
                id: MessageId::new("m1")?,
                conversation_id: conv_id.clone(),
                parent_id: None,
                role: Role::User,
                content: "Old prompt".to_owned(),
                images: Vec::new(),
                reasoning_content: None,
                model_label: None,
                metrics: None,
                created_at_unix_ms: 100,
            },
            ChatMessage {
                id: MessageId::new("m2")?,
                conversation_id: conv_id.clone(),
                parent_id: None,
                role: Role::Assistant,
                content: "Stale assistant reply".to_owned(),
                images: Vec::new(),
                reasoning_content: None,
                model_label: None,
                metrics: None,
                created_at_unix_ms: 200,
            },
        ],
        active_leaf_id: None,
        created_at_unix_ms: 100,
        updated_at_unix_ms: 200,
    };
    repo.save_conversation(&initial_conv).await?;

    let mut coordinator =
        CoordinatorHandle::spawn_headless(repo.clone(), Arc::new(StaticReplyProvider)).await?;

    coordinator
        .cmd_tx
        .send(CoordinatorCommand::LoadAttachment {
            path: code_path.display().to_string(),
        })?;
    match next_coordinator_event(&mut coordinator).await? {
        CoordinatorEvent::AttachmentLoaded(PendingAttachment::Text(txt)) => {
            assert_eq!(txt.language, "rust");
            assert!(txt.content.contains("dispatch_wgsl"));
        }
        other => anyhow::bail!("expected text attachment, got {other:?}"),
    }

    coordinator
        .cmd_tx
        .send(CoordinatorCommand::LoadAttachment {
            path: png_path.display().to_string(),
        })?;
    let loaded_img = match next_coordinator_event(&mut coordinator).await? {
        CoordinatorEvent::AttachmentLoaded(PendingAttachment::Image(img)) => img,
        other => anyhow::bail!("expected image attachment, got {other:?}"),
    };
    assert_eq!(loaded_img.mime_type, "image/png");

    coordinator
        .cmd_tx
        .send(CoordinatorCommand::UpsertPromptPreset(SystemPromptPreset {
            id: "custom-p1".to_owned(),
            name: "Kernel Expert".to_owned(),
            content: "Optimize memory coalescing.".to_owned(),
            is_builtin: false,
            updated_at_unix_ms: 300,
        }))?;
    assert!(matches!(
        next_coordinator_event(&mut coordinator).await?,
        CoordinatorEvent::PresetsUpdated { .. }
    ));

    coordinator
        .cmd_tx
        .send(CoordinatorCommand::UpsertSamplingProfile(SamplingProfile {
            id: "custom-s1".to_owned(),
            name: "Zero Temp".to_owned(),
            temperature: 0.0,
            top_p: 1.0,
            min_p: 0.05,
            repeat_penalty: 1.0,
            max_tokens: Some(1024),
            ctx_size: 8192,
            seed: Some(7),
            is_builtin: false,
            updated_at_unix_ms: 301,
        }))?;
    assert!(matches!(
        next_coordinator_event(&mut coordinator).await?,
        CoordinatorEvent::PresetsUpdated { .. }
    ));

    let mut truncated = initial_conv.clone();
    truncated.messages = vec![ChatMessage {
        id: MessageId::new("m1-edited")?,
        conversation_id: conv_id.clone(),
        parent_id: None,
        role: Role::User,
        content: "Edited prompt with image".to_owned(),
        images: vec![loaded_img],
        reasoning_content: None,
        model_label: None,
        metrics: None,
        created_at_unix_ms: 300,
    }];
    truncated.updated_at_unix_ms = 300;

    let req = InferenceRequest {
        request_id: RequestId::new(900),
        model,
        messages: truncated.messages.clone(),
        params: truncated.params.clone(),
        offload_plan: None,
    };
    coordinator
        .cmd_tx
        .send(CoordinatorCommand::StartChatStream {
            conversation: Box::new(truncated.clone()),
            request: Box::new(req),
            sync_messages: true,
        })?;

    loop {
        let msg = tokio::time::timeout(Duration::from_secs(2), coordinator.events_rx.next())
            .await?
            .ok_or_else(|| anyhow::anyhow!("closed"))?;
        if matches!(msg, UiMessage::Stream(StreamEvent::Completed { .. })) {
            break;
        }
    }

    let stored = repo
        .load_conversation(&conv_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("missing conversation"))?;
    assert_eq!(stored.messages.len(), 1);
    assert_eq!(stored.messages[0].id.as_str(), "m1-edited");
    assert_eq!(stored.messages[0].images.len(), 1);

    coordinator
        .cmd_tx
        .send(CoordinatorCommand::ExportConversation {
            conversation: Box::new(stored),
            format: ExportFormat::Markdown,
        })?;
    match next_coordinator_event(&mut coordinator).await? {
        CoordinatorEvent::ConversationExported { path, format } => {
            assert_eq!(format, ExportFormat::Markdown);
            let md = std::fs::read_to_string(&path)?;
            let _ = std::fs::remove_file(&path);
            assert!(md.contains("# Studio Pipeline"));
            assert!(md.contains("preview.png"));
        }
        other => anyhow::bail!("expected ConversationExported, got {other:?}"),
    }

    let _ = std::fs::remove_dir_all(&scratch_dir);
    Ok(())
}

#[tokio::test]
async fn coordinator_persists_lifecycle_unload_and_exit_handshake() -> anyhow::Result<()> {
    let repo = SqliteRepository::open_in_memory()?;
    let model = ModelDescriptor {
        id: "qwen3-local".to_owned(),
        display_name: "Qwen3 Local".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: "/models/qwen3.gguf".to_owned(),
        gguf: None,
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: false,
    };
    repo.upsert_model(&model).await?;

    let mut coordinator =
        CoordinatorHandle::spawn_headless(repo.clone(), Arc::new(StaticReplyProvider)).await?;

    coordinator
        .cmd_tx
        .send(CoordinatorCommand::SaveActiveModel {
            model_id: Some(model.id.clone()),
        })?;
    coordinator
        .cmd_tx
        .send(CoordinatorCommand::Core(yali_core::AppCommand::UnloadModel))?;
    coordinator
        .cmd_tx
        .send(CoordinatorCommand::SaveLifecycleSettings {
            auto_load_last_model: true,
            eject_model_on_exit: false,
        })?;
    match next_coordinator_event(&mut coordinator).await? {
        CoordinatorEvent::SettingsSaved { settings, .. } => {
            assert!(settings.auto_load_last_model);
            assert!(!settings.eject_model_on_exit);
            assert_eq!(settings.active_model_id, None);
            assert_eq!(settings.last_used_model_id.as_deref(), Some("qwen3-local"));
        }
        other => anyhow::bail!("expected SettingsSaved, got {other:?}"),
    }
    assert!(repo.load_auto_load_last_model().await?);
    assert!(!repo.load_eject_model_on_exit().await?);
    assert_eq!(
        repo.load_last_used_model_id().await?.as_deref(),
        Some("qwen3-local")
    );
    verify_capability_update_and_exit(&mut coordinator, &model.id).await
}

async fn verify_capability_update_and_exit(
    coordinator: &mut CoordinatorHandle,
    model_id: &str,
) -> anyhow::Result<()> {
    coordinator
        .cmd_tx
        .send(CoordinatorCommand::UpdateModelCapabilities {
            model_id: model_id.to_owned(),
            supports_reasoning: true,
            supports_vision: true,
            mmproj_path: Some("/models/mmproj-qwen3.gguf".to_owned()),
        })?;
    match next_coordinator_event(coordinator).await? {
        CoordinatorEvent::ModelsUpdated { models, .. } => {
            let updated = models
                .iter()
                .find(|m| m.id == model_id)
                .ok_or_else(|| anyhow::anyhow!("missing {model_id}"))?;
            assert!(updated.supports_reasoning);
            assert!(updated.supports_vision);
            assert_eq!(
                updated.mmproj_path.as_deref(),
                Some("/models/mmproj-qwen3.gguf")
            );
        }
        other => anyhow::bail!("expected ModelsUpdated, got {other:?}"),
    }

    coordinator
        .cmd_tx
        .send(CoordinatorCommand::ShutdownForExit)?;
    assert!(matches!(
        next_coordinator_event(coordinator).await?,
        CoordinatorEvent::ExitReady
    ));
    Ok(())
}
