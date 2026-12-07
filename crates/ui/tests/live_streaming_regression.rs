use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use tokio::sync::Notify;
use yali::coordinator::CoordinatorHandle;
use yali::message::{BootstrapSnapshot, CoordinatorEvent, StudioSettings, UiMessage};
use yali::state::AppState;
use yali_core::{
    BackendKind, BoxFuture, CancellationToken, Conversation, ConversationId, CoreError, EventSink,
    GenerationParams, InferenceProvider, InferenceRequest, ModelDescriptor, Role,
    StorageRepository, StreamEvent, UsageStats,
};
use yali_storage::SqliteRepository;

struct GatedProvider {
    gate: Arc<Notify>,
}

impl InferenceProvider for GatedProvider {
    fn kind(&self) -> BackendKind {
        BackendKind::LlamaServerLocal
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
        let gate = Arc::clone(&self.gate);
        Box::pin(async move {
            let request_id = request.request_id;
            sink.send(StreamEvent::ReasoningDelta {
                request_id,
                delta: "Step 1. ".to_owned(),
            })
            .await?;
            gate.notified().await;

            sink.send(StreamEvent::TokenDelta {
                request_id,
                delta: "Hello".to_owned(),
            })
            .await?;
            gate.notified().await;

            sink.send(StreamEvent::TokenDelta {
                request_id,
                delta: ", live".to_owned(),
            })
            .await?;
            sink.send(StreamEvent::UsageStats {
                request_id,
                stats: UsageStats {
                    prompt_tokens: 10,
                    completion_tokens: 2,
                    tokens_per_second: 52.4,
                    elapsed_ms: 38,
                    ttft_ms: None,
                },
            })
            .await?;
            gate.notified().await;

            sink.send(StreamEvent::TokenDelta {
                request_id,
                delta: " world!".to_owned(),
            })
            .await?;
            sink.send(StreamEvent::Completed {
                request_id,
                finish_reason: Some("stop".to_owned()),
            })
            .await
        })
    }
}

async fn boot_gated_session() -> anyhow::Result<(AppState, CoordinatorHandle, Arc<Notify>)> {
    let repo = SqliteRepository::open_in_memory()?;
    let model = ModelDescriptor {
        id: "qwen3-8b-q4".to_owned(),
        display_name: "Qwen3 8B Q4_K_M".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: "/models/qwen3-8b.gguf".to_owned(),
        gguf: None,
        mmproj_path: None,
        supports_reasoning: true,
        supports_vision: false,
    };
    StorageRepository::upsert_model(&repo, &model)?;
    let seed_conv = Conversation {
        id: ConversationId::new("conv-live-ui")?,
        title: "Live Stream Regression".to_owned(),
        model_id: Some(model.id.clone()),
        params: GenerationParams::default(),
        messages: Vec::new(),
        created_at_unix_ms: 1_700_000_000_000,
        updated_at_unix_ms: 1_700_000_000_000,
        active_leaf_id: None,
    };
    StorageRepository::save_conversation(&repo, &seed_conv)?;

    let gate = Arc::new(Notify::new());
    let provider = Arc::new(GatedProvider {
        gate: Arc::clone(&gate),
    });
    let coordinator = CoordinatorHandle::spawn_headless(repo, provider).await?;

    let mut state = AppState::default();
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Ready(
        coordinator.cmd_tx.clone(),
    )));
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Bootstrapped(
        Box::new(BootstrapSnapshot {
            conversations: vec![seed_conv],
            models: vec![model],
            offload_plans: Vec::new(),
            mmproj_sizes: Vec::new(),
            hardware: None,
            settings: StudioSettings {
                auto_load_last_model: true,
                last_used_model_id: Some("qwen3-8b-q4".to_owned()),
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
    Ok((state, coordinator, gate))
}

async fn next_stream_message(handle: &mut CoordinatorHandle) -> anyhow::Result<UiMessage> {
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(2), handle.events_rx.next())
            .await?
            .ok_or_else(|| anyhow::anyhow!("coordinator closed before stream event"))?;
        if matches!(msg, UiMessage::Stream(_) | UiMessage::StreamBatch { .. }) {
            return Ok(msg);
        }
    }
}

#[tokio::test]
async fn token_deltas_update_visible_ui_state_incrementally_before_completed() -> anyhow::Result<()>
{
    let (mut state, mut coordinator, gate) = boot_gated_session().await?;
    let paste = iced::widget::text_editor::Edit::Paste(Arc::new("Stream token by token".into()));
    let _ = state.update(UiMessage::ComposerAction(
        iced::widget::text_editor::Action::Edit(paste),
    ));
    let _ = state.update(UiMessage::SubmitPrompt);
    assert!(state.is_streaming() && state.layout.chat_pinned_to_bottom);
    assert_eq!(state.active_entries.len(), 2);
    assert_eq!(state.active_entries[1].message.role, Role::Assistant);

    let _ = state.update(next_stream_message(&mut coordinator).await?);
    assert!(state.is_streaming());
    assert_eq!(
        state.active_entries[1].message.reasoning_content.as_deref(),
        Some("Step 1. ")
    );

    gate.notify_one();
    let _ = state.update(next_stream_message(&mut coordinator).await?);
    assert!(state.is_streaming());
    assert_eq!(state.active_entries[1].message.content, "Hello");
    assert!(!state.active_entries[1].markdown.items().is_empty());

    let _ = state.update(UiMessage::ChatFeedScrolled {
        pinned_to_bottom: false,
        show_scroll_to_bottom: true,
    });
    assert!(!state.layout.chat_pinned_to_bottom);

    gate.notify_one();
    let _ = state.update(next_stream_message(&mut coordinator).await?);
    let _ = state.update(next_stream_message(&mut coordinator).await?);
    assert!(state.is_streaming() && !state.layout.chat_pinned_to_bottom);
    assert_eq!(state.active_entries[1].message.content, "Hello, live");
    assert!(
        state
            .active_stream
            .as_ref()
            .is_some_and(|s| (s.live_tps - 52.4).abs() < f64::EPSILON)
    );

    gate.notify_one();
    let _ = state.update(next_stream_message(&mut coordinator).await?);
    assert_eq!(
        state.active_entries[1].message.content,
        "Hello, live world!"
    );

    let msg_done = next_stream_message(&mut coordinator).await?;
    assert!(matches!(
        msg_done,
        UiMessage::Stream(StreamEvent::Completed { .. })
    ));
    let _ = state.update(msg_done);
    assert!(!state.is_streaming());
    Ok(())
}
