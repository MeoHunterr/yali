use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use yali_core::{
    BackendKind, CancellationToken, ChatMessage, ConversationId, CoreError, GenerationParams,
    InferenceRequest, MessageId, ModelDescriptor, RequestId, Role, StreamEvent,
};

use crate::http_client::{EndpointConfig, HttpStreamClient, bounded_event_channel};
use crate::mock_server::{MockHttpServer, MockReply};
use crate::sse::{ParsedSseItem, SseParser, TokenUsage};

type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

fn build_request(
    kind: BackendKind,
    model_id: &str,
    location: &str,
) -> Result<InferenceRequest, CoreError> {
    let conv_id = ConversationId::new("conv-test")?;
    Ok(InferenceRequest {
        request_id: RequestId::new(99),
        model: ModelDescriptor {
            id: model_id.to_owned(),
            display_name: model_id.to_owned(),
            backend: kind,
            location: location.to_owned(),
            gguf: None,
            mmproj_path: None,
            supports_reasoning: true,
            supports_vision: false,
        },
        messages: vec![ChatMessage {
            id: MessageId::new("msg-1")?,
            conversation_id: conv_id,
            role: Role::User,
            content: "Hello".to_owned(),
            images: Vec::new(),
            reasoning_content: None,
            metrics: None,
            created_at_unix_ms: 1_700_000_000_000,
            parent_id: None,
            model_label: None,
        }],
        params: GenerationParams {
            system_prompt: Some("Reply tersely.".to_owned()),
            thinking_enabled: true,
            ..GenerationParams::default()
        },
        offload_plan: None,
    })
}

async fn drain_events(rx: &mut mpsc::Receiver<StreamEvent>) -> Vec<StreamEvent> {
    let mut out = Vec::new();
    while let Some(ev) = rx.recv().await {
        out.push(ev);
    }
    out
}

#[test]
fn sse_parser_handles_single_byte_utf8_and_crlf_splits() -> TestResult {
    let raw = concat!(
        "\u{feff}: keep-alive\r\n\r\n",
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"思\"}}]}\r\n\r\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"🦀—ok\"},\"finish_reason\":\"stop\"}]}\r\n\r\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":6,\"completion_tokens\":3}}\r\n\r\n",
        "data: [DONE]\r\n\r\n"
    );

    let mut parser = SseParser::new();
    let mut collected = Vec::new();
    for byte in raw.as_bytes() {
        collected.extend(parser.push_bytes(std::slice::from_ref(byte))?);
    }
    collected.extend(parser.finish()?);

    assert_eq!(
        collected,
        vec![
            ParsedSseItem::ReasoningDelta("思".to_owned()),
            ParsedSseItem::ContentDelta("🦀—ok".to_owned()),
            ParsedSseItem::FinishReason("stop".to_owned()),
            ParsedSseItem::Usage(TokenUsage {
                prompt_tokens: 6,
                completion_tokens: 3,
            }),
            ParsedSseItem::Done,
        ]
    );
    Ok(())
}

#[tokio::test]
async fn streams_normal_sse_tokens_and_calculates_usage_stats() -> TestResult {
    let chunks = vec![
        b"data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}\n\n".to_vec(),
        b"data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\n".to_vec(),
        b"data: {\"choices\":[{\"delta\":{\"content\":\" world\"},\"finish_reason\":\"stop\"}]}\n\n"
            .to_vec(),
        b"data: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":2}}\n\n"
            .to_vec(),
        b"data: [DONE]\n\n".to_vec(),
    ];
    let server = MockHttpServer::start(vec![MockReply::SseChunks {
        chunks,
        chunk_delay: Duration::from_millis(8),
    }])
    .await?;

    let client = HttpStreamClient::new()?;
    let endpoint = EndpointConfig::new(&server.base_url).with_api_key("sk-test-token");
    let request = build_request(BackendKind::OpenAiCompatible, "gpt-test", &server.base_url)?;
    let (sink, mut rx) = bounded_event_channel(16);
    client
        .stream_chat(
            BackendKind::OpenAiCompatible,
            &endpoint,
            request,
            sink.as_ref(),
            CancellationToken::new().into(),
        )
        .await?;
    drop(sink);

    let events = drain_events(&mut rx).await;
    assert_eq!(events.len(), 4);
    assert!(matches!(&events[0], StreamEvent::TokenDelta { delta, .. } if delta == "Hello"));
    assert!(matches!(&events[1], StreamEvent::TokenDelta { delta, .. } if delta == " world"));
    assert!(matches!(
        &events[2],
        StreamEvent::UsageStats { stats, .. }
            if stats.prompt_tokens == 12 && stats.completion_tokens == 2 && stats.tokens_per_second > 0.0
    ));
    assert!(
        matches!(&events[3], StreamEvent::Completed { finish_reason: Some(r), .. } if r == "stop")
    );

    let recorded = server.recorded_requests().await;
    assert_eq!(
        (recorded[0].method.as_str(), recorded[0].path.as_str()),
        ("POST", "/v1/chat/completions")
    );
    assert_eq!(
        recorded[0].header("authorization"),
        Some("Bearer sk-test-token")
    );
    assert!(recorded[0].body.contains("\"Reply tersely.\""));
    Ok(())
}

#[tokio::test]
async fn reassembles_split_utf8_and_crlf_across_network_frames() -> TestResult {
    let mut frame1 = b"data: {\"choices\":[{\"delta\":{\"content\":\"".to_vec();
    frame1.extend_from_slice(&[0xF0, 0x9F]);
    let frame2 = vec![0xA6, 0x80, 0xE4];
    let mut frame3 = vec![0xB8, 0xAD];
    frame3.extend_from_slice(b"!\"}}]}\r");
    let frame4 = b"\n\r".to_vec();
    let frame5 = b"\ndata: [DONE]\r\n\r\n".to_vec();

    let server = MockHttpServer::start(vec![MockReply::SseChunks {
        chunks: vec![frame1, frame2, frame3, frame4, frame5],
        chunk_delay: Duration::from_millis(12),
    }])
    .await?;

    let client = HttpStreamClient::new()?;
    let endpoint = EndpointConfig::new(&server.base_url);
    let request = build_request(BackendKind::Ollama, "qwen2.5:7b", &server.base_url)?;
    let (tx, mut rx) = mpsc::channel(8);
    client
        .stream_chat_mpsc(
            BackendKind::Ollama,
            &endpoint,
            request,
            tx,
            CancellationToken::new(),
        )
        .await?;

    let events = drain_events(&mut rx).await;
    assert!(
        matches!(events.first(), Some(StreamEvent::TokenDelta { delta, .. }) if delta == "🦀中!")
    );
    assert!(
        events
            .iter()
            .any(|ev| matches!(ev, StreamEvent::UsageStats { .. }))
    );
    assert!(
        events
            .iter()
            .any(|ev| matches!(ev, StreamEvent::Completed { .. }))
    );
    Ok(())
}

#[tokio::test]
async fn emits_reasoning_deltas_before_content_deltas() -> TestResult {
    let chunks = vec![
        b"data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"step 1\"}}]}\n\n".to_vec(),
        b"data: {\"choices\":[{\"delta\":{\"reasoning_content\":\", step 2\"}}]}\n\n".to_vec(),
        b"data: {\"choices\":[{\"delta\":{\"content\":\"42\"},\"finish_reason\":\"stop\"}]}\n\n"
            .to_vec(),
        b"data: [DONE]\n\n".to_vec(),
    ];
    let server = MockHttpServer::start(vec![MockReply::SseChunks {
        chunks,
        chunk_delay: Duration::from_millis(5),
    }])
    .await?;

    let client = HttpStreamClient::new()?;
    let endpoint = EndpointConfig::new(&server.base_url);
    let request = build_request(
        BackendKind::OpenAiCompatible,
        "deepseek-r1",
        &server.base_url,
    )?;
    let (tx, mut rx) = mpsc::channel(16);
    client
        .stream_chat_mpsc(
            BackendKind::OpenAiCompatible,
            &endpoint,
            request,
            tx,
            CancellationToken::new(),
        )
        .await?;

    let events = drain_events(&mut rx).await;
    assert!(matches!(&events[0], StreamEvent::ReasoningDelta { delta, .. } if delta == "step 1"));
    assert!(matches!(&events[1], StreamEvent::ReasoningDelta { delta, .. } if delta == ", step 2"));
    assert!(matches!(&events[2], StreamEvent::TokenDelta { delta, .. } if delta == "42"));
    Ok(())
}

#[tokio::test]
async fn surfaces_http_4xx_and_5xx_error_bodies() -> TestResult {
    let server = MockHttpServer::start(vec![
        MockReply::Json {
            status: "401 Unauthorized",
            body: "{\"error\":{\"message\":\"invalid bearer key\"}}".to_owned(),
        },
        MockReply::Json {
            status: "503 Service Unavailable",
            body: "model slot busy".to_owned(),
        },
    ])
    .await?;

    let client = HttpStreamClient::new()?;
    let endpoint = EndpointConfig::new(&server.base_url);

    let (tx_401, mut rx_401) = mpsc::channel(8);
    let req_401 = build_request(BackendKind::OpenAiCompatible, "m1", &server.base_url)?;
    let err_401 = client
        .stream_chat_mpsc(
            BackendKind::OpenAiCompatible,
            &endpoint,
            req_401,
            tx_401,
            CancellationToken::new(),
        )
        .await;
    assert!(
        matches!(&err_401, Err(CoreError::Backend { message, .. }) if message.contains("401") && message.contains("invalid bearer key"))
    );
    assert!(matches!(
        drain_events(&mut rx_401).await.as_slice(),
        [StreamEvent::Failed { .. }]
    ));

    let (tx_503, mut rx_503) = mpsc::channel(8);
    let req_503 = build_request(BackendKind::Ollama, "m2", &server.base_url)?;
    let err_503 = client
        .stream_chat_mpsc(
            BackendKind::Ollama,
            &endpoint,
            req_503,
            tx_503,
            CancellationToken::new(),
        )
        .await;
    assert!(
        matches!(&err_503, Err(CoreError::Backend { message, .. }) if message.contains("503") && message.contains("model slot busy"))
    );
    assert!(matches!(
        drain_events(&mut rx_503).await.as_slice(),
        [StreamEvent::Failed { .. }]
    ));
    Ok(())
}

async fn spawn_gated_sse_server(
    release_server: Arc<tokio::sync::Notify>,
) -> Result<(String, tokio::task::JoinHandle<std::io::Result<()>>), std::io::Error> {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await?;
        let _ = socket.set_nodelay(true);
        let req = crate::mock_server::read_http_request(&mut socket).await?;
        assert!(req.body.contains("\"stream\":true"));
        assert_eq!(req.header("accept-encoding"), Some("identity"));

        let frames: [&[u8]; 3] = [
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"<think>\\nplan\"}}]}\n",
            b"data: {\"choices\":[{\"delta\":{\"content\":\"</think>\\nFirst\"}}]}\n",
            b"data: {\"choices\":[{\"delta\":{\"content\":\" token\"}}]}\n",
        ];
        for frame in frames {
            socket.write_all(frame).await?;
            socket.flush().await?;
            release_server.notified().await;
        }
        socket
            .write_all(
                b"data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\ndata: [DONE]\n",
            )
            .await?;
        socket.flush().await
    });
    Ok((format!("http://127.0.0.1:{port}"), task))
}

#[tokio::test]
async fn flushes_single_newline_sse_and_think_tags_before_stream_completes() -> TestResult {
    let release_next = Arc::new(tokio::sync::Notify::new());
    let (base_url, server_task) = spawn_gated_sse_server(Arc::clone(&release_next)).await?;
    let client = HttpStreamClient::new()?;
    let endpoint = EndpointConfig::new(&base_url);
    let request = build_request(BackendKind::LlamaServerLocal, "qwen3-8b", &base_url)?;
    let (tx, mut rx) = mpsc::channel(16);
    let stream_task = tokio::spawn(async move {
        client
            .stream_chat_mpsc(
                BackendKind::LlamaServerLocal,
                &endpoint,
                request,
                tx,
                CancellationToken::new(),
            )
            .await
    });

    let ev1 = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await?;
    assert!(matches!(ev1, Some(StreamEvent::ReasoningDelta { delta, .. }) if delta == "plan"));
    assert!(!stream_task.is_finished());

    release_next.notify_one();
    let ev2 = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await?;
    assert!(matches!(ev2, Some(StreamEvent::TokenDelta { delta, .. }) if delta == "First"));
    assert!(!stream_task.is_finished());

    release_next.notify_one();
    let ev3 = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await?;
    assert!(matches!(ev3, Some(StreamEvent::TokenDelta { delta, .. }) if delta == " token"));
    assert!(!stream_task.is_finished());

    release_next.notify_one();
    let rest = drain_events(&mut rx).await;
    assert!(
        rest.iter()
            .any(|e| matches!(e, StreamEvent::Completed { .. }))
    );
    stream_task.await??;
    server_task.await??;
    Ok(())
}
