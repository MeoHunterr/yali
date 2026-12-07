#![allow(clippy::too_many_lines)]

use std::error::Error;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};

use yali_core::{
    BackendKind, CancellationToken, ChatMessage, Conversation, ConversationId, CoreError,
    EventSink, GenerationParams, GgufMetadata, GpuDevice, GpuVendor, HardwareProbe,
    HardwareProfile, InferenceProvider, InferenceRequest, MessageId, ModelDescriptor, OffloadPlan,
    RequestId, Role, StorageRepository, TokenMetrics, UsageStats,
};

struct CountingWaker {
    wakes: AtomicUsize,
}

impl Wake for CountingWaker {
    fn wake(self: Arc<Self>) {
        self.wakes.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn ids_reject_blank_values() {
    assert!(matches!(
        ConversationId::new(""),
        Err(CoreError::Validation(_))
    ));
    assert!(matches!(
        ConversationId::new("   "),
        Err(CoreError::Validation(_))
    ));
    assert!(matches!(
        MessageId::new("\t\n"),
        Err(CoreError::Validation(_))
    ));
}

#[test]
fn generation_params_enforce_bounds() {
    assert!(GenerationParams::default().validate().is_ok());

    let invalid_cases = [
        GenerationParams {
            temperature: -0.1,
            ..GenerationParams::default()
        },
        GenerationParams {
            temperature: 2.1,
            ..GenerationParams::default()
        },
        GenerationParams {
            temperature: f32::NAN,
            ..GenerationParams::default()
        },
        GenerationParams {
            top_p: 0.0,
            ..GenerationParams::default()
        },
        GenerationParams {
            top_p: 1.01,
            ..GenerationParams::default()
        },
        GenerationParams {
            top_p: f32::INFINITY,
            ..GenerationParams::default()
        },
        GenerationParams {
            max_tokens: Some(0),
            ..GenerationParams::default()
        },
        GenerationParams {
            context_length: 0,
            ..GenerationParams::default()
        },
    ];

    for params in invalid_cases {
        assert!(matches!(params.validate(), Err(CoreError::Validation(_))));
    }
}

#[test]
fn conversation_validates_timestamps_and_message_ownership() -> Result<(), Box<dyn Error>> {
    let conv_id = ConversationId::new("conv-a")?;
    let other_id = ConversationId::new("conv-b")?;

    let bad_timestamps = Conversation {
        id: conv_id.clone(),
        title: "Test".to_owned(),
        model_id: None,
        params: GenerationParams::default(),
        messages: Vec::new(),
        created_at_unix_ms: 200,
        updated_at_unix_ms: 100,
        active_leaf_id: None,
    };
    assert!(matches!(
        bad_timestamps.validate(),
        Err(CoreError::Validation(_))
    ));

    let mismatched_message = Conversation {
        id: conv_id,
        title: "Test".to_owned(),
        model_id: None,
        params: GenerationParams::default(),
        messages: vec![ChatMessage {
            id: MessageId::new("msg-1")?,
            conversation_id: other_id,
            role: Role::User,
            content: "hi".to_owned(),
            images: Vec::new(),
            reasoning_content: None,
            metrics: None,
            created_at_unix_ms: 150,
            parent_id: None,
            model_label: None,
        }],
        created_at_unix_ms: 100,
        updated_at_unix_ms: 200,
        active_leaf_id: None,
    };
    assert!(matches!(
        mismatched_message.validate(),
        Err(CoreError::Validation(_))
    ));
    Ok(())
}

#[test]
fn hardware_and_offload_invariants() {
    let bad_gpu = GpuDevice {
        index: 0,
        name: "GPU0".to_owned(),
        vendor: GpuVendor::Nvidia,
        total_vram_bytes: 8_000,
        free_vram_bytes: 9_000,
    };
    assert!(matches!(bad_gpu.validate(), Err(CoreError::Validation(_))));

    let profile = HardwareProfile {
        total_system_ram_bytes: 32_000,
        available_system_ram_bytes: 16_000,
        cpu_cores: 8,
        gpus: vec![
            GpuDevice {
                index: 0,
                name: "A".to_owned(),
                vendor: GpuVendor::Nvidia,
                total_vram_bytes: u64::MAX - 10,
                free_vram_bytes: 1_000,
            },
            GpuDevice {
                index: 1,
                name: "B".to_owned(),
                vendor: GpuVendor::Amd,
                total_vram_bytes: 5_000,
                free_vram_bytes: 2_000,
            },
        ],
    };
    assert!(profile.validate().is_ok());
    assert_eq!(profile.total_vram_bytes(), u64::MAX);
    assert_eq!(profile.free_vram_bytes(), 3_000);

    let inconsistent_fit = OffloadPlan {
        n_gpu_layers: 16,
        total_layers: 32,
        estimated_vram_bytes: 4_000,
        fits_entirely_in_vram: true,
    };
    assert!(matches!(
        inconsistent_fit.validate(),
        Err(CoreError::Validation(_))
    ));

    let overflow_layers = OffloadPlan {
        n_gpu_layers: 33,
        total_layers: 32,
        estimated_vram_bytes: 4_000,
        fits_entirely_in_vram: false,
    };
    assert!(matches!(
        overflow_layers.validate(),
        Err(CoreError::Validation(_))
    ));
}

#[test]
fn model_gguf_and_inference_request_invariants() {
    let invalid_gguf = GgufMetadata {
        architecture: "llama".to_owned(),
        parameter_count: 8_000_000_000,
        quantization: "Q4_K_M".to_owned(),
        block_count: 0,
        context_length: 8192,
        file_size_bytes: 4_000_000_000,
        kv_head_count: None,
        kv_key_length: None,
        kv_value_length: None,
    };
    assert!(matches!(
        invalid_gguf.validate(),
        Err(CoreError::Validation(_))
    ));

    let model = ModelDescriptor {
        id: "m1".to_owned(),
        display_name: "Model 1".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: "/tmp/model.gguf".to_owned(),
        gguf: None,
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: false,
    };
    let empty_request = InferenceRequest {
        request_id: RequestId::new(1),
        model,
        messages: Vec::new(),
        params: GenerationParams::default(),
        offload_plan: None,
    };
    assert!(matches!(
        empty_request.validate(),
        Err(CoreError::Validation(_))
    ));
}

#[test]
fn usage_stats_converts_to_token_metrics() {
    let stats = UsageStats {
        prompt_tokens: 100,
        completion_tokens: 50,
        tokens_per_second: 42.5,
        elapsed_ms: 1_176,
        ttft_ms: None,
    };
    let metrics = TokenMetrics::from(stats);
    assert_eq!(metrics.total_tokens(), 150);
    assert_eq!(metrics.elapsed_ms, 1_176);
}

#[test]
fn cancellation_token_wakes_registered_futures() {
    let token = CancellationToken::new();
    let cloned = token.clone();
    assert!(!token.is_cancelled());

    let counter = Arc::new(CountingWaker {
        wakes: AtomicUsize::new(0),
    });
    let waker = Waker::from(Arc::clone(&counter));
    let mut cx = Context::from_waker(&waker);

    let mut fut = Box::pin(cloned.cancelled());
    assert_eq!(Pin::as_mut(&mut fut).poll(&mut cx), Poll::Pending);
    assert_eq!(counter.wakes.load(Ordering::SeqCst), 0);

    token.cancel();
    assert!(cloned.is_cancelled());
    assert_eq!(counter.wakes.load(Ordering::SeqCst), 1);
    assert_eq!(Pin::as_mut(&mut fut).poll(&mut cx), Poll::Ready(()));
}

#[test]
fn core_traits_are_dyn_compatible() {
    fn _assert_dyn(
        _probe: &dyn HardwareProbe,
        _storage: &dyn StorageRepository,
        _sink: &dyn EventSink,
        _provider: &dyn InferenceProvider,
    ) {
    }
}

#[test]
fn context_cap_attachment_limits_magic_bytes_fences_exports_and_debug_redaction() {
    use yali_core::{
        ApiServerConfig, ExportFormat, ImageAttachment, MAX_ATTACHMENTS_PER_TURN,
        MAX_CONTEXT_LENGTH, TextAttachment, format_prompt_with_attachments,
        has_valid_image_magic_bytes, sanitize_export_filename,
    };

    let valid_params = GenerationParams {
        context_length: MAX_CONTEXT_LENGTH,
        ..GenerationParams::default()
    };
    assert!(valid_params.validate().is_ok());
    let over_params = GenerationParams {
        context_length: MAX_CONTEXT_LENGTH + 1,
        ..GenerationParams::default()
    };
    assert!(matches!(
        over_params.validate(),
        Err(CoreError::Validation(_))
    ));

    let bad_b64 = ImageAttachment {
        filename: "pic.png".to_owned(),
        mime_type: "image/png".to_owned(),
        data_base64: "not valid base64!!!".to_owned(),
    };
    assert!(matches!(bad_b64.validate(), Err(CoreError::Validation(_))));

    assert!(has_valid_image_magic_bytes(
        "image/png",
        &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0]
    ));
    assert!(!has_valid_image_magic_bytes("image/png", b"not-a-png"));
    assert!(has_valid_image_magic_bytes(
        "image/jpeg",
        &[0xFF, 0xD8, 0xFF, 0xE0]
    ));
    assert!(has_valid_image_magic_bytes(
        "image/webp",
        b"RIFFxxxxWEBPdata"
    ));
    assert!(!has_valid_image_magic_bytes("image/webp", b"RIFFxxxxAVI "));

    let Ok(conv_id) = ConversationId::new("c-att") else {
        return;
    };
    let Ok(msg_id) = MessageId::new("m-att") else {
        return;
    };
    let Ok(sample_img) = ImageAttachment::from_bytes("a.png", &[0x89, b'P', b'N', b'G']) else {
        return;
    };
    let too_many_imgs = ChatMessage {
        id: msg_id,
        conversation_id: conv_id,
        role: Role::User,
        content: "hi".to_owned(),
        images: vec![sample_img; MAX_ATTACHMENTS_PER_TURN + 1],
        reasoning_content: None,
        metrics: None,
        created_at_unix_ms: 1,
        parent_id: None,
        model_label: None,
    };
    assert!(matches!(
        too_many_imgs.validate(),
        Err(CoreError::Validation(_))
    ));

    let tricky = TextAttachment {
        filename: "evil`name\ninjected.rs".to_owned(),
        language: "rust```evil\n".to_owned(),
        content: "fn main() {}".to_owned(),
    };
    assert!(tricky.validate().is_err());
    let formatted = format_prompt_with_attachments("check", &[tricky]);
    assert!(!formatted.contains("```rust```"));
    assert!(!formatted.contains("evil`name"));

    let Ok(sym_id) = ConversationId::new("___") else {
        return;
    };
    assert_eq!(
        sanitize_export_filename("CON", &sym_id, ExportFormat::Markdown),
        "chat-con.md"
    );
    assert_eq!(
        sanitize_export_filename("nul", &sym_id, ExportFormat::Json),
        "chat-nul.json"
    );

    let cfg = ApiServerConfig {
        port: 11435,
        enable_cors: false,
        api_key: Some("sk-top-secret-key".to_owned()),
    };
    let dbg = format!("{cfg:?}");
    assert!(!dbg.contains("sk-top-secret-key"));
    assert!(dbg.contains("<redacted>"));
}
