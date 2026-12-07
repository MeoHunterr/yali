#![allow(clippy::too_many_lines)]

use std::error::Error;
#[cfg(unix)]
use std::sync::Arc;
#[cfg(unix)]
use std::time::Duration;

use serde_json::Value;
use yali_core::{
    BackendKind, ChatMessage, ConversationId, GenerationParams, ImageAttachment, InferenceRequest,
    MessageId, ModelDescriptor, RequestId, Role,
};
#[cfg(unix)]
use yali_core::{CancellationToken, EventSink, InferenceProvider, StreamEvent};

#[cfg(unix)]
use crate::http_client::bounded_event_channel;
#[cfg(unix)]
use crate::llama_process::LlamaServerConfig;
#[cfg(unix)]
use crate::process_tests::{create_dummy_gguf, ensure_mock_launcher};
#[cfg(unix)]
use crate::provider::{BackendConfig, UnifiedInferenceProvider};
use crate::wire_payload::WireChatRequest;

type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

#[test]
fn multimodal_wire_payload_serializes_openai_image_url_parts_and_sampling() -> TestResult {
    let conv_id = ConversationId::new("conv-mm")?;
    let png = ImageAttachment::from_bytes("chart.png", &[0x89, b'P', b'N', b'G'])?;
    let webp = ImageAttachment::from_bytes("photo.webp", b"RIFFwebp")?;

    let req = InferenceRequest {
        request_id: RequestId::new(11),
        model: ModelDescriptor {
            id: "qwen2.5-vl-7b".to_owned(),
            display_name: "Qwen 2.5 VL".to_owned(),
            backend: BackendKind::LlamaServerLocal,
            location: "/models/qwen2.5-vl-7b.gguf".to_owned(),
            gguf: None,
            mmproj_path: Some("/models/mmproj-qwen2.5-vl-f16.gguf".to_owned()),
            supports_reasoning: false,
            supports_vision: true,
        },
        messages: vec![
            ChatMessage {
                id: MessageId::new("m-user-1")?,
                conversation_id: conv_id.clone(),
                role: Role::User,
                content: "Compare these two figures".to_owned(),
                images: vec![png, webp],
                reasoning_content: None,
                metrics: None,
                created_at_unix_ms: 100,
                parent_id: None,
                model_label: None,
            },
            ChatMessage {
                id: MessageId::new("m-asst-1")?,
                conversation_id: conv_id,
                role: Role::Assistant,
                content: "Both figures show monotonic scaling.".to_owned(),
                images: Vec::new(),
                reasoning_content: None,
                metrics: None,
                created_at_unix_ms: 200,
                parent_id: None,
                model_label: None,
            },
        ],
        params: GenerationParams {
            temperature: 0.15,
            top_p: 0.9,
            min_p: 0.05,
            repeat_penalty: 1.08,
            max_tokens: Some(2048),
            context_length: 8192,
            seed: Some(12345),
            system_prompt: Some("Analyze images accurately.".to_owned()),
            thinking_enabled: false,
            vision_enabled: true,
            ..GenerationParams::default()
        },
        offload_plan: None,
    };

    let llama_wire = serde_json::to_value(WireChatRequest::from_request(
        BackendKind::LlamaServerLocal,
        &req,
    ))?;
    assert_eq!(llama_wire["seed"], 12345);
    assert!((llama_wire["min_p"].as_f64().ok_or("missing min_p")? - 0.05).abs() < 1e-5);
    assert!(
        (llama_wire["repeat_penalty"]
            .as_f64()
            .ok_or("missing repeat_penalty")?
            - 1.08)
            .abs()
            < 1e-5
    );

    let msgs = llama_wire["messages"]
        .as_array()
        .ok_or("messages not array")?;
    assert_eq!(msgs.len(), 3);
    assert_eq!(
        msgs[0]["content"],
        Value::String("Analyze images accurately.".to_owned())
    );
    assert_eq!(
        msgs[2]["content"],
        Value::String("Both figures show monotonic scaling.".to_owned())
    );

    let parts = msgs[1]["content"]
        .as_array()
        .ok_or("multimodal content must serialize as array")?;
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0]["type"], "text");
    assert_eq!(parts[0]["text"], "Compare these two figures");
    assert_eq!(parts[1]["type"], "image_url");
    assert!(
        parts[1]["image_url"]["url"]
            .as_str()
            .ok_or("missing png url")?
            .starts_with("data:image/png;base64,")
    );
    assert_eq!(parts[2]["type"], "image_url");
    assert!(
        parts[2]["image_url"]["url"]
            .as_str()
            .ok_or("missing webp url")?
            .starts_with("data:image/webp;base64,")
    );

    let openai_wire = serde_json::to_value(WireChatRequest::from_request(
        BackendKind::OpenAiCompatible,
        &req,
    ))?;
    assert!(openai_wire.get("min_p").is_none());
    assert!(openai_wire.get("repeat_penalty").is_none());
    assert_eq!(openai_wire["seed"], 12345);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn passes_mmproj_flag_to_local_llama_server() -> TestResult {
    let launcher = ensure_mock_launcher()?;
    let model_gguf = create_dummy_gguf("vl-weights.gguf")?;
    let mmproj_gguf = create_dummy_gguf("mmproj-vl-f16.gguf")?;

    let provider = UnifiedInferenceProvider::new(BackendConfig {
        llama_server: LlamaServerConfig {
            binary_path: launcher,
            startup_timeout: Duration::from_secs(3),
            health_poll_interval: Duration::from_millis(20),
            shutdown_timeout: Duration::from_secs(1),
            extra_args: Vec::new(),
        },
        ..BackendConfig::default()
    })?;

    let req = InferenceRequest {
        request_id: RequestId::new(501),
        model: ModelDescriptor {
            id: "vl-weights".to_owned(),
            display_name: "VL Weights".to_owned(),
            backend: BackendKind::LlamaServerLocal,
            location: model_gguf.display().to_string(),
            gguf: None,
            mmproj_path: Some(mmproj_gguf.display().to_string()),
            supports_reasoning: false,
            supports_vision: true,
        },
        messages: vec![ChatMessage {
            id: MessageId::new("m-vl")?,
            conversation_id: ConversationId::new("c-vl")?,
            role: Role::User,
            content: "Describe image".to_owned(),
            images: vec![ImageAttachment::from_bytes("pic.jpg", &[0xFF, 0xD8, 0xFF])?],
            reasoning_content: None,
            metrics: None,
            created_at_unix_ms: 1,
            parent_id: None,
            model_label: None,
        }],
        params: GenerationParams::default(),
        offload_plan: None,
    };

    let (sink, mut rx) = bounded_event_channel(8);
    let dyn_sink: Arc<dyn EventSink> = sink;
    provider
        .stream_chat(req.clone(), dyn_sink, CancellationToken::new())
        .await?;

    let mut delta_text = String::new();
    while let Some(ev) = rx.recv().await {
        if let StreamEvent::TokenDelta { delta, .. } = ev {
            delta_text.push_str(&delta);
        }
    }
    assert!(delta_text.contains("model=vl-weights"));
    assert!(delta_text.contains("mmproj=mmproj-vl-f16"));

    let mut text_only_req = req;
    text_only_req.request_id = RequestId::new(502);
    text_only_req.params.vision_enabled = false;
    let (sink2, mut rx2) = bounded_event_channel(8);
    let dyn_sink2: Arc<dyn EventSink> = sink2;
    provider
        .stream_chat(text_only_req, dyn_sink2, CancellationToken::new())
        .await?;

    let mut text_only_delta = String::new();
    while let Some(ev) = rx2.recv().await {
        if let StreamEvent::TokenDelta { delta, .. } = ev {
            text_only_delta.push_str(&delta);
        }
    }
    provider.shutdown().await?;
    assert!(text_only_delta.contains("model=vl-weights"));
    assert!(!text_only_delta.contains("mmproj="));
    Ok(())
}
