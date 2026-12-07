use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Notify, mpsc, watch};
use yali_core::{
    BackendKind, CancellationToken, ChatMessage, ConversationId, CoreError, GenerationParams,
    InferenceRequest, MessageId, ModelDescriptor, RequestId, Role, StreamEvent,
};

use crate::http_client::{EndpointConfig, HttpStreamClient};
use crate::mock_server::{MockHttpServer, MockReply};

type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

fn sample_cancel_request(kind: BackendKind, base_url: &str) -> Result<InferenceRequest, CoreError> {
    let conv_id = ConversationId::new("conv-cancel")?;
    Ok(InferenceRequest {
        request_id: RequestId::new(77),
        model: ModelDescriptor {
            id: "cancel-model".to_owned(),
            display_name: "Cancel Model".to_owned(),
            backend: kind,
            location: base_url.to_owned(),
            gguf: None,
            mmproj_path: None,
            supports_reasoning: false,
            supports_vision: false,
        },
        messages: vec![ChatMessage {
            id: MessageId::new("msg-cancel")?,
            conversation_id: conv_id,
            role: Role::User,
            content: "Stream long text".to_owned(),
            images: Vec::new(),
            reasoning_content: None,
            metrics: None,
            created_at_unix_ms: 1_700_000_000_000,
            parent_id: None,
            model_label: None,
        }],
        params: GenerationParams::default(),
        offload_plan: None,
    })
}

#[tokio::test]
async fn aborts_mid_stream_via_watch_channel() -> TestResult {
    let first_sent = Arc::new(Notify::new());
    let disconnected = Arc::new(Notify::new());
    let server = MockHttpServer::start(vec![MockReply::HoldAfterFirstChunk {
        first_chunk: b"data: {\"choices\":[{\"delta\":{\"content\":\"Partial\"}}]}\n\n".to_vec(),
        first_sent: Arc::clone(&first_sent),
        client_disconnected: Arc::clone(&disconnected),
    }])
    .await?;

    let client = HttpStreamClient::new()?;
    let endpoint = EndpointConfig::new(&server.base_url);
    let (watch_tx, watch_rx) = watch::channel(false);
    let (tx, mut rx) = mpsc::channel(8);
    let req = sample_cancel_request(BackendKind::OpenAiCompatible, &server.base_url)?;
    let handle = tokio::spawn(async move {
        client
            .stream_chat_mpsc(BackendKind::OpenAiCompatible, &endpoint, req, tx, watch_rx)
            .await
    });

    let first_ev = rx.recv().await.ok_or("missing first delta")?;
    assert!(matches!(first_ev, StreamEvent::TokenDelta { .. }));
    watch_tx.send(true)?;

    let res = tokio::time::timeout(Duration::from_secs(1), handle).await??;
    assert_eq!(res, Err(CoreError::Cancelled));
    tokio::time::timeout(Duration::from_secs(1), disconnected.notified()).await?;
    assert_eq!(
        rx.recv().await,
        Some(StreamEvent::Cancelled {
            request_id: RequestId::new(77),
        })
    );
    Ok(())
}

#[tokio::test]
async fn aborts_mid_stream_via_cancellation_token() -> TestResult {
    let first_sent = Arc::new(Notify::new());
    let disconnected = Arc::new(Notify::new());
    let server = MockHttpServer::start(vec![MockReply::HoldAfterFirstChunk {
        first_chunk: b"data: {\"choices\":[{\"delta\":{\"content\":\"Partial\"}}]}\n\n".to_vec(),
        first_sent: Arc::clone(&first_sent),
        client_disconnected: Arc::clone(&disconnected),
    }])
    .await?;

    let client = HttpStreamClient::new()?;
    let endpoint = EndpointConfig::new(&server.base_url);
    let token = CancellationToken::new();
    let token_clone = token.clone();
    let (tx, mut rx) = mpsc::channel(8);
    let req = sample_cancel_request(BackendKind::Ollama, &server.base_url)?;
    let handle = tokio::spawn(async move {
        client
            .stream_chat_mpsc(BackendKind::Ollama, &endpoint, req, tx, token_clone)
            .await
    });

    let first_ev = rx.recv().await.ok_or("missing first delta")?;
    assert!(matches!(first_ev, StreamEvent::TokenDelta { .. }));
    token.cancel();

    let res = tokio::time::timeout(Duration::from_secs(1), handle).await??;
    assert_eq!(res, Err(CoreError::Cancelled));
    tokio::time::timeout(Duration::from_secs(1), disconnected.notified()).await?;
    assert_eq!(
        rx.recv().await,
        Some(StreamEvent::Cancelled {
            request_id: RequestId::new(77),
        })
    );
    Ok(())
}
