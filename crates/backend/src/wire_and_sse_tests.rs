use std::error::Error;
use std::sync::Arc;

use yali_core::{
    BackendKind, CancellationToken, ChatMessage, ConversationId, EventSink, GenerationParams,
    ImageAttachment, InferenceProvider, InferenceRequest, MessageId, ModelDescriptor, OffloadPlan,
    RequestId, Role, SamplingProfile, StreamEvent,
};

use crate::http_client::bounded_event_channel;
use crate::llama_spec::LlamaLaunchSpec;
use crate::provider::{BackendConfig, UnifiedInferenceProvider, build_local_launch_spec};
use crate::sse::{ParsedSseItem, SseParser};
use crate::wire::resolve_chat_url_for;
use crate::wire_payload::{WireChatRequest, looks_like_vision_model};

type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

fn sample_request(
    backend: BackendKind,
    min_p: f32,
) -> Result<InferenceRequest, Box<dyn Error + Send + Sync>> {
    let conv_id = ConversationId::new("conv-wire")?;
    Ok(InferenceRequest {
        request_id: RequestId::new(1),
        model: ModelDescriptor {
            id: "qwen3-8b".to_owned(),
            display_name: "Qwen3 8B".to_owned(),
            backend,
            location: "/models/qwen3.gguf".to_owned(),
            gguf: None,
            mmproj_path: None,
            supports_reasoning: true,
            supports_vision: false,
        },
        messages: vec![ChatMessage {
            id: MessageId::new("m1")?,
            conversation_id: conv_id,
            role: Role::User,
            content: "Hello".to_owned(),
            images: Vec::new(),
            reasoning_content: None,
            metrics: None,
            created_at_unix_ms: 1,
            parent_id: None,
            model_label: None,
        }],
        params: GenerationParams {
            temperature: 0.6,
            top_p: 0.95,
            min_p,
            repeat_penalty: 1.0,
            max_tokens: Some(512),
            context_length: 8192,
            seed: Some(42),
            system_prompt: None,
            thinking_enabled: true,
            vision_enabled: false,
            ..GenerationParams::default()
        },
        offload_plan: None,
    })
}

#[test]
fn preserves_min_p_zero_for_llama_and_maps_ollama_options_and_chat_url() -> TestResult {
    let reasoning = SamplingProfile::builtin_profiles()
        .into_iter()
        .find(|p| p.name.eq_ignore_ascii_case("Reasoning"))
        .ok_or("missing Reasoning preset")?;
    assert_eq!(reasoning.min_p, 0.0);

    let mut req = sample_request(BackendKind::LlamaServerLocal, 0.05)?;
    reasoning.apply_to(&mut req.params);
    assert_eq!(req.params.min_p, 0.0);

    let llama_json = serde_json::to_value(WireChatRequest::from_request(
        BackendKind::LlamaServerLocal,
        &req,
    ))?;
    assert_eq!(llama_json["min_p"], serde_json::json!(0.0));

    let ollama_json =
        serde_json::to_value(WireChatRequest::from_request(BackendKind::Ollama, &req))?;
    assert_eq!(ollama_json["options"]["num_ctx"], req.params.context_length);
    assert_eq!(ollama_json["options"]["min_p"], serde_json::json!(0.0));
    assert!(
        (ollama_json["options"]["temperature"]
            .as_f64()
            .ok_or("missing temp")?
            - f64::from(req.params.temperature))
        .abs()
            < 1e-5
    );
    assert!(
        (ollama_json["options"]["top_p"]
            .as_f64()
            .ok_or("missing top_p")?
            - f64::from(req.params.top_p))
        .abs()
            < 1e-5
    );
    assert_eq!(
        ollama_json["options"]["seed"],
        req.params
            .seed
            .map(serde_json::Value::from)
            .unwrap_or(serde_json::Value::Null)
    );
    assert_eq!(
        resolve_chat_url_for(BackendKind::Ollama, "http://127.0.0.1:11434"),
        "http://127.0.0.1:11434/api/chat"
    );
    assert_eq!(
        resolve_chat_url_for(BackendKind::Ollama, "http://127.0.0.1:11434/v1"),
        "http://127.0.0.1:11434/v1/chat/completions"
    );
    Ok(())
}

#[test]
fn sse_suppresses_native_reasoning_and_empty_think_tags_when_thinking_disabled() -> TestResult {
    let mut parser = SseParser::with_thinking(false);
    let stream = concat!(
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"\\n\\n\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"residual thought\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"<think>\\n\\n</think>\\nAnswer\"}}]}\n\n",
        "data: [DONE]\n\n"
    );
    let mut items = parser.push_bytes(stream.as_bytes())?;
    items.extend(parser.finish()?);

    assert!(
        !items
            .iter()
            .any(|it| matches!(it, ParsedSseItem::ReasoningDelta(_))),
        "thinking_enabled=false must emit zero ReasoningDelta items, got {items:?}"
    );
    let content: String = items
        .iter()
        .filter_map(|it| match it {
            ParsedSseItem::ContentDelta(s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(content, "Answer");
    Ok(())
}

#[test]
fn gemma3_1b_and_non_chat_models_are_not_marked_vision() {
    for non_vision in [
        "gemma-3-1b",
        "gemma-3-1b-it",
        "gemma3:1b",
        "gemma-3-270m-it",
        "Qwen3-ASR-1.7B",
        "nomic-embed-text",
        "bge-reranker-v2-m3",
    ] {
        assert!(
            !looks_like_vision_model(non_vision),
            "expected non-vision: {non_vision}"
        );
    }
    for vision in [
        "gemma-3-4b-it",
        "gemma-3-12b-it",
        "gemma-3-27b-it",
        "gemma3:4b",
        "gemma3:12b",
        "gemma3:latest",
        "qwen2.5-vl-7b",
    ] {
        assert!(looks_like_vision_model(vision), "expected vision: {vision}");
    }
}

#[tokio::test]
async fn decouples_vision_from_mmproj_path_and_blocks_images_without_vision() -> TestResult {
    let mut req = sample_request(BackendKind::LlamaServerLocal, 0.05)?;
    req.model.mmproj_path = Some("/models/mmproj-audio.gguf".to_owned());
    req.model.supports_vision = false;
    assert!(!req.model.is_vision_capable());

    req.params.vision_enabled = true;
    let spec = build_local_launch_spec(&req)?;
    assert_eq!(spec.mmproj_path, None);

    req.messages[0].images.push(ImageAttachment::from_bytes(
        "pic.png",
        &[0x89, b'P', b'N', b'G'],
    )?);
    let provider = UnifiedInferenceProvider::new(BackendConfig::default())?;
    let (sink, mut rx) = bounded_event_channel(8);
    let dyn_sink: Arc<dyn EventSink> = sink;
    let err = provider
        .stream_chat(req, dyn_sink, CancellationToken::new())
        .await;
    assert!(err.is_err());
    assert!(matches!(rx.recv().await, Some(StreamEvent::Failed { .. })));

    let full_plan = OffloadPlan {
        n_gpu_layers: 27,
        total_layers: 27,
        estimated_vram_bytes: 1_200_000_000,
        fits_entirely_in_vram: true,
    };
    let full_spec = LlamaLaunchSpec::new("/models/gemma3.gguf", 4096, Some(full_plan))?;
    assert_eq!(full_spec.n_gpu_layers, 999);
    Ok(())
}
