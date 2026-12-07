use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt;
use tokio::sync::Notify;
use yali::coordinator::CoordinatorHandle;
use yali::message::{CoordinatorCommand, UiMessage};
use yali_backend::{ParsedSseItem, SseParser};
use yali_core::{
    AppCommand, BackendKind, BoxFuture, CancellationToken, Conversation, ConversationId, CoreError,
    EventSink, GenerationParams, InferenceProvider, InferenceRequest, ModelDescriptor, RequestId,
    Role, StorageRepository, StreamEvent, UsageStats,
};
use yali_storage::SqliteRepository;

enum MockStreamPlan {
    SseFrames(Vec<Vec<u8>>),
    HoldAfterFrame {
        first_frame: Vec<u8>,
        first_emitted: Arc<Notify>,
    },
}

struct MockSseProvider {
    plans: Mutex<VecDeque<MockStreamPlan>>,
    recorded: Mutex<Vec<InferenceRequest>>,
}

impl MockSseProvider {
    fn new(plans: Vec<MockStreamPlan>) -> Self {
        Self {
            plans: Mutex::new(VecDeque::from(plans)),
            recorded: Mutex::new(Vec::new()),
        }
    }

    fn recorded_requests(&self) -> Vec<InferenceRequest> {
        match self.recorded.lock() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    fn pop_plan(&self) -> Result<MockStreamPlan, CoreError> {
        let mut guard = match self.plans.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.pop_front().ok_or_else(|| CoreError::Backend {
            kind: BackendKind::OpenAiCompatible,
            message: "no mock SSE stream plan queued".to_owned(),
        })
    }
}

impl InferenceProvider for MockSseProvider {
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
        cancel: CancellationToken,
    ) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async move {
            request.validate()?;
            {
                let mut guard = match self.recorded.lock() {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
                guard.push(request.clone());
            }
            let plan = self.pop_plan()?;
            run_mock_plan(request.request_id, plan, sink.as_ref(), cancel).await
        })
    }
}

async fn run_mock_plan(
    request_id: RequestId,
    plan: MockStreamPlan,
    sink: &dyn EventSink,
    cancel: CancellationToken,
) -> Result<(), CoreError> {
    match plan {
        MockStreamPlan::SseFrames(frames) => {
            stream_sse_frames(request_id, frames, sink, &cancel).await
        }
        MockStreamPlan::HoldAfterFrame {
            first_frame,
            first_emitted,
        } => {
            let mut parser = SseParser::new();
            let items = parser
                .push_bytes(&first_frame)
                .map_err(|e| CoreError::Serialization(e.to_string()))?;
            let _ = forward_sse_items(request_id, items, sink).await?;
            first_emitted.notify_waiters();
            cancel.cancelled().await;
            sink.send(StreamEvent::Cancelled { request_id }).await?;
            Err(CoreError::Cancelled)
        }
    }
}

async fn stream_sse_frames(
    request_id: RequestId,
    frames: Vec<Vec<u8>>,
    sink: &dyn EventSink,
    cancel: &CancellationToken,
) -> Result<(), CoreError> {
    let mut parser = SseParser::new();
    let mut finish_reason = None;
    for frame in frames {
        if cancel.is_cancelled() {
            sink.send(StreamEvent::Cancelled { request_id }).await?;
            return Err(CoreError::Cancelled);
        }
        let items = parser
            .push_bytes(&frame)
            .map_err(|e| CoreError::Serialization(e.to_string()))?;
        if let Some(reason) = forward_sse_items(request_id, items, sink).await? {
            finish_reason = Some(reason);
        }
        tokio::task::yield_now().await;
    }
    let trailing = parser
        .finish()
        .map_err(|e| CoreError::Serialization(e.to_string()))?;
    if let Some(reason) = forward_sse_items(request_id, trailing, sink).await? {
        finish_reason = Some(reason);
    }
    sink.send(StreamEvent::Completed {
        request_id,
        finish_reason,
    })
    .await
}

async fn forward_sse_items(
    request_id: RequestId,
    items: Vec<ParsedSseItem>,
    sink: &dyn EventSink,
) -> Result<Option<String>, CoreError> {
    let mut finish_reason = None;
    for item in items {
        match item {
            ParsedSseItem::ReasoningDelta(delta) => {
                sink.send(StreamEvent::ReasoningDelta { request_id, delta })
                    .await?;
            }
            ParsedSseItem::ContentDelta(delta) => {
                sink.send(StreamEvent::TokenDelta { request_id, delta })
                    .await?;
            }
            ParsedSseItem::Usage(u) => {
                let stats = UsageStats {
                    prompt_tokens: u.prompt_tokens,
                    completion_tokens: u.completion_tokens,
                    tokens_per_second: 128.5,
                    elapsed_ms: 62,
                    ttft_ms: None,
                };
                sink.send(StreamEvent::UsageStats { request_id, stats })
                    .await?;
            }
            ParsedSseItem::FinishReason(reason) => finish_reason = Some(reason),
            ParsedSseItem::Done => {}
        }
    }
    Ok(finish_reason)
}

fn seed_memory_repo(repo: &dyn StorageRepository) -> anyhow::Result<(ConversationId, String)> {
    let model_id = "qwen2.5-coder-7b".to_owned();
    repo.upsert_model(&ModelDescriptor {
        id: model_id.clone(),
        display_name: "Qwen 2.5 Coder 7B".to_owned(),
        backend: BackendKind::OpenAiCompatible,
        location: "http://127.0.0.1:8080/v1".to_owned(),
        gguf: None,
        mmproj_path: None,
        supports_reasoning: true,
        supports_vision: false,
    })?;
    let conv_id = ConversationId::new("conv-e2e-1")?;
    repo.save_conversation(&Conversation {
        id: conv_id.clone(),
        title: "Headless Coordinator Test".to_owned(),
        model_id: Some(model_id.clone()),
        params: GenerationParams::default(),
        messages: Vec::new(),
        created_at_unix_ms: 1_700_000_000_000,
        updated_at_unix_ms: 1_700_000_000_000,
        active_leaf_id: None,
    })?;
    Ok((conv_id, model_id))
}

async fn collect_until_terminal(
    handle: &mut CoordinatorHandle,
) -> anyhow::Result<Vec<StreamEvent>> {
    let mut events = Vec::new();
    loop {
        let next = tokio::time::timeout(Duration::from_secs(2), handle.events_rx.next())
            .await?
            .ok_or_else(|| anyhow::anyhow!("coordinator event channel closed unexpectedly"))?;
        let stream_ev = match next {
            UiMessage::Stream(ev) | UiMessage::StreamBatch { event: ev, .. } => Some(ev),
            _ => None,
        };
        if let Some(ev) = stream_ev {
            let is_terminal = matches!(
                ev,
                StreamEvent::Completed { .. }
                    | StreamEvent::Cancelled { .. }
                    | StreamEvent::Failed { .. }
            );
            events.push(ev);
            if is_terminal {
                return Ok(events);
            }
        }
    }
}

async fn dispatch_send(
    handle: &CoordinatorHandle,
    request_id: u64,
    conv_id: &ConversationId,
    model_id: &str,
    content: &str,
) -> anyhow::Result<RequestId> {
    let req_id = RequestId::new(request_id);
    handle
        .cmd_tx
        .send(CoordinatorCommand::Core(AppCommand::SendMessage {
            request_id: req_id,
            conversation_id: conv_id.clone(),
            model_id: model_id.to_owned(),
            content: content.to_owned(),
        }))?;
    Ok(req_id)
}

fn concat_deltas(events: &[StreamEvent]) -> (String, String) {
    let mut reasoning = String::new();
    let mut text = String::new();
    for ev in events {
        match ev {
            StreamEvent::ReasoningDelta { delta, .. } => reasoning.push_str(delta),
            StreamEvent::TokenDelta { delta, .. } => text.push_str(delta),
            _ => {}
        }
    }
    (reasoning, text)
}

#[tokio::test]
async fn send_message_streams_sse_deltas_and_persists_assistant_in_sqlite() -> anyhow::Result<()> {
    let repo = SqliteRepository::open_in_memory()?;
    let storage: &dyn StorageRepository = &repo;
    let (conv_id, model_id) = seed_memory_repo(storage)?;

    let sse_frames = [
        &b"data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Analyze ownership. \"}}]}\n\n"[..],
        &b"data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Draft answer.\"}}]}\n\n"[..],
        &b"data: {\"choices\":[{\"delta\":{\"content\":\"Zero-cost \"}}]}\n\n"[..],
        &b"data: {\"choices\":[{\"delta\":{\"content\":\"abstractions.\"},\"finish_reason\":\"stop\"}]}\n\n"[..],
        &b"data: {\"choices\":[],\"usage\":{\"prompt_tokens\":24,\"completion_tokens\":8}}\n\n"[..],
        &b"data: [DONE]\n\n"[..],
    ]
    .into_iter()
    .map( <[u8]>::to_vec )
    .collect();
    let mock = Arc::new(MockSseProvider::new(vec![MockStreamPlan::SseFrames(
        sse_frames,
    )]));
    let mut coordinator =
        CoordinatorHandle::spawn_headless(repo.clone(), Arc::clone(&mock) as _).await?;

    let req_id = dispatch_send(&coordinator, 101, &conv_id, &model_id, "Summarize Rust.").await?;
    let events = collect_until_terminal(&mut coordinator).await?;
    let (streamed_reasoning, streamed_text) = concat_deltas(&events);
    assert_eq!(streamed_reasoning, "Analyze ownership. Draft answer.");
    assert_eq!(streamed_text, "Zero-cost abstractions.");
    assert!(events.iter().any(|e| {
        matches!(e, StreamEvent::Completed { request_id, finish_reason: Some(r) } if *request_id == req_id && r == "stop")
    }));

    let stored = storage
        .load_conversation(&conv_id)?
        .ok_or_else(|| anyhow::anyhow!("conversation missing from in-memory SQLite"))?;
    assert_eq!(stored.messages.len(), 2);
    assert_eq!(stored.messages[0].role, Role::User);
    assert_eq!(stored.messages[1].role, Role::Assistant);
    assert_eq!(stored.messages[1].content, "Zero-cost abstractions.");
    assert_eq!(
        stored.messages[1].reasoning_content.as_deref(),
        Some("Analyze ownership. Draft answer.")
    );
    let metrics = stored.messages[1]
        .metrics
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("assistant metrics missing in SQLite"))?;
    assert_eq!((metrics.prompt_tokens, metrics.completion_tokens), (24, 8));
    assert_eq!(mock.recorded_requests().len(), 1);
    Ok(())
}

#[tokio::test]
async fn multi_turn_history_and_cancel_generation_persist_cleanly() -> anyhow::Result<()> {
    let repo = SqliteRepository::open_in_memory()?;
    let (conv_id, model_id) = seed_memory_repo(&repo)?;
    let first_emitted = Arc::new(Notify::new());

    let plans = vec![
        MockStreamPlan::SseFrames(vec![
            b"data: {\"choices\":[{\"delta\":{\"content\":\"First reply\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_vec(),
        ]),
        MockStreamPlan::HoldAfterFrame {
            first_frame: b"data: {\"choices\":[{\"delta\":{\"content\":\"Partial second\"}}]}\n\n"
                .to_vec(),
            first_emitted: Arc::clone(&first_emitted),
        },
    ];
    let mock = Arc::new(MockSseProvider::new(plans));
    let mut coordinator =
        CoordinatorHandle::spawn_headless(repo.clone(), Arc::clone(&mock) as _).await?;

    let _ = dispatch_send(&coordinator, 1, &conv_id, &model_id, "Turn one").await?;
    let _ = collect_until_terminal(&mut coordinator).await?;

    let cancel_req = dispatch_send(&coordinator, 2, &conv_id, &model_id, "Turn two").await?;
    tokio::time::timeout(Duration::from_secs(2), first_emitted.notified()).await?;
    coordinator
        .cmd_tx
        .send(CoordinatorCommand::Core(AppCommand::CancelGeneration {
            request_id: cancel_req,
        }))?;

    let turn2_events = collect_until_terminal(&mut coordinator).await?;
    let (_, partial_text) = concat_deltas(&turn2_events);
    assert_eq!(partial_text, "Partial second");
    assert!(
        turn2_events.iter().any(
            |e| matches!(e, StreamEvent::Cancelled { request_id } if *request_id == cancel_req)
        )
    );

    let recorded = mock.recorded_requests();
    assert_eq!((recorded.len(), recorded[1].messages.len()), (2, 3));
    assert_eq!(recorded[1].messages[1].content, "First reply");

    let stored = repo
        .load_conversation(&conv_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("missing conversation"))?;
    assert_eq!(stored.messages.len(), 4);
    assert_eq!(stored.messages[3].content, "Partial second");
    Ok(())
}
