use std::error::Error;

use yali_core::{
    ApiRequestLog, ApiServerConfig, ApiServerStatus, AppCommand, BackendKind, ChatMessage,
    Conversation, ConversationId, CoreError, DEFAULT_API_SERVER_PORT, DownloadId, EngineBackend,
    EngineInstallPhase, EngineInstallProgress, GenerationParams, GgufMetadata, GpuDevice,
    GpuVendor, HardwareProfile, HubSearchQuery, InferenceRequest, MessageId, ModelDescriptor,
    OffloadPlan, RequestId, Role, StreamEvent, TokenMetrics, UsageStats,
};

fn sample_model() -> ModelDescriptor {
    ModelDescriptor {
        id: "qwen2.5-7b-q4".to_owned(),
        display_name: "Qwen 2.5 7B Q4_K_M".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: "/models/qwen2.5-7b-q4_k_m.gguf".to_owned(),
        gguf: Some(GgufMetadata {
            architecture: "qwen2".to_owned(),
            parameter_count: 7_615_616_512,
            quantization: "Q4_K_M".to_owned(),
            block_count: 28,
            context_length: 32_768,
            file_size_bytes: 4_683_073_536,
            kv_head_count: None,
            kv_key_length: None,
            kv_value_length: None,
        }),
        mmproj_path: None,
        supports_reasoning: true,
        supports_vision: false,
    }
}

fn sample_conversation() -> Result<Conversation, CoreError> {
    let conversation_id = ConversationId::new("conv-001")?;
    let user_msg = ChatMessage {
        id: MessageId::new("msg-001")?,
        conversation_id: conversation_id.clone(),
        role: Role::User,
        content: "Explain KV cache quantization.".to_owned(),
        images: Vec::new(),
        reasoning_content: None,
        metrics: None,
        created_at_unix_ms: 1_700_000_000_000,
        parent_id: None,
        model_label: None,
    };
    let assistant_msg = ChatMessage {
        id: MessageId::new("msg-002")?,
        conversation_id: conversation_id.clone(),
        role: Role::Assistant,
        content: "KV cache quantization compresses attention keys and values.".to_owned(),
        images: Vec::new(),
        reasoning_content: Some("Recall memory bandwidth savings for long contexts.".to_owned()),
        metrics: Some(TokenMetrics {
            prompt_tokens: 18,
            completion_tokens: 12,
            tokens_per_second: 64.5,
            elapsed_ms: 186,
            ttft_ms: None,
        }),
        created_at_unix_ms: 1_700_000_001_000,
        parent_id: None,
        model_label: None,
    };
    Ok(Conversation {
        id: conversation_id,
        title: "KV Cache".to_owned(),
        model_id: Some("qwen2.5-7b-q4".to_owned()),
        params: GenerationParams {
            temperature: 0.5,
            top_p: 0.95,
            min_p: 0.05,
            repeat_penalty: 1.05,
            max_tokens: Some(1024),
            context_length: 8192,
            seed: Some(42),
            system_prompt: Some("Be concise.".to_owned()),
            thinking_enabled: true,
            vision_enabled: false,
            flash_attention: true,
            kv_cache_quant: yali_core::KvCacheQuant::Q8_0,
        },
        messages: vec![user_msg, assistant_msg],
        created_at_unix_ms: 1_700_000_000_000,
        updated_at_unix_ms: 1_700_000_001_000,
        active_leaf_id: None,
    })
}

#[test]
fn conversation_and_model_roundtrip_json() -> Result<(), Box<dyn Error>> {
    let conversation = sample_conversation()?;
    conversation.validate()?;
    let conv_json = serde_json::to_string(&conversation)?;
    let decoded_conv: Conversation = serde_json::from_str(&conv_json)?;
    assert_eq!(conversation, decoded_conv);

    let model = sample_model();
    model.validate()?;
    let model_json = serde_json::to_string(&model)?;
    let decoded_model: ModelDescriptor = serde_json::from_str(&model_json)?;
    assert_eq!(model, decoded_model);
    Ok(())
}

#[test]
fn hardware_and_offload_plan_roundtrip_json() -> Result<(), Box<dyn Error>> {
    let profile = HardwareProfile {
        total_system_ram_bytes: 64 * 1024 * 1024 * 1024,
        available_system_ram_bytes: 48 * 1024 * 1024 * 1024,
        cpu_cores: 16,
        gpus: vec![
            GpuDevice {
                index: 0,
                name: "RTX 4090".to_owned(),
                vendor: GpuVendor::Nvidia,
                total_vram_bytes: 24 * 1024 * 1024 * 1024,
                free_vram_bytes: 22 * 1024 * 1024 * 1024,
            },
            GpuDevice {
                index: 1,
                name: "Radeon RX 7900 XTX".to_owned(),
                vendor: GpuVendor::Amd,
                total_vram_bytes: 24 * 1024 * 1024 * 1024,
                free_vram_bytes: 20 * 1024 * 1024 * 1024,
            },
        ],
    };
    profile.validate()?;
    let profile_json = serde_json::to_string(&profile)?;
    let decoded_profile: HardwareProfile = serde_json::from_str(&profile_json)?;
    assert_eq!(profile, decoded_profile);

    let plan = OffloadPlan {
        n_gpu_layers: 28,
        total_layers: 28,
        estimated_vram_bytes: 5_500_000_000,
        fits_entirely_in_vram: true,
    };
    plan.validate()?;
    let plan_json = serde_json::to_string(&plan)?;
    let decoded_plan: OffloadPlan = serde_json::from_str(&plan_json)?;
    assert_eq!(plan, decoded_plan);
    Ok(())
}

#[test]
fn app_commands_roundtrip_json() -> Result<(), Box<dyn Error>> {
    let conv_id = ConversationId::new("conv-cmd")?;
    let commands = vec![
        AppCommand::CreateConversation {
            title: "New Chat".to_owned(),
            model_id: None,
            params: GenerationParams::default(),
        },
        AppCommand::SelectConversation {
            conversation_id: conv_id.clone(),
        },
        AppCommand::DeleteConversation {
            conversation_id: conv_id.clone(),
        },
        AppCommand::UpdateGenerationParams {
            conversation_id: conv_id.clone(),
            params: GenerationParams::default(),
        },
        AppCommand::SendMessage {
            request_id: RequestId::new(42),
            conversation_id: conv_id.clone(),
            model_id: "llama3".to_owned(),
            content: "Hello".to_owned(),
        },
        AppCommand::CancelGeneration {
            request_id: RequestId::new(42),
        },
        AppCommand::RefreshModels {
            backend: BackendKind::Ollama,
        },
        AppCommand::SelectModel {
            conversation_id: conv_id,
            model_id: "llama3".to_owned(),
        },
        AppCommand::ProbeHardware,
        AppCommand::SearchHub {
            query: HubSearchQuery::default(),
        },
        AppCommand::InspectHubModel {
            repo_id: "Qwen/Qwen2.5-7B-GGUF".to_owned(),
        },
        AppCommand::PauseDownload {
            download_id: DownloadId::new("dl-1")?,
        },
        AppCommand::ResumeDownload {
            download_id: DownloadId::new("dl-1")?,
        },
        AppCommand::CancelDownload {
            download_id: DownloadId::new("dl-1")?,
        },
    ];

    let json = serde_json::to_string(&commands)?;
    let decoded: Vec<AppCommand> = serde_json::from_str(&json)?;
    assert_eq!(commands, decoded);
    Ok(())
}

#[test]
fn stream_events_roundtrip_json() -> Result<(), Box<dyn Error>> {
    let request_id = RequestId::new(7);
    let events = vec![
        StreamEvent::ReasoningDelta {
            request_id,
            delta: "step 1".to_owned(),
        },
        StreamEvent::TokenDelta {
            request_id,
            delta: "answer".to_owned(),
        },
        StreamEvent::UsageStats {
            request_id,
            stats: UsageStats {
                prompt_tokens: 10,
                completion_tokens: 20,
                tokens_per_second: 88.25,
                elapsed_ms: 227,
                ttft_ms: Some(42),
            },
        },
        StreamEvent::Completed {
            request_id,
            finish_reason: Some("stop".to_owned()),
        },
        StreamEvent::Cancelled { request_id },
        StreamEvent::Failed {
            request_id,
            error: CoreError::Backend {
                kind: BackendKind::OpenAiCompatible,
                message: "upstream 503".to_owned(),
            },
        },
    ];

    for event in &events {
        assert_eq!(event.request_id(), request_id);
    }
    let events_json = serde_json::to_string(&events)?;
    let decoded_events: Vec<StreamEvent> = serde_json::from_str(&events_json)?;
    assert_eq!(events, decoded_events);
    Ok(())
}

#[test]
fn inference_request_roundtrip_json() -> Result<(), Box<dyn Error>> {
    let conversation = sample_conversation()?;
    let request = InferenceRequest {
        request_id: RequestId::new(7),
        model: sample_model(),
        messages: conversation.messages,
        params: conversation.params,
        offload_plan: Some(OffloadPlan {
            n_gpu_layers: 20,
            total_layers: 28,
            estimated_vram_bytes: 3_900_000_000,
            fits_entirely_in_vram: false,
        }),
    };
    request.validate()?;
    let req_json = serde_json::to_string(&request)?;
    let decoded_req: InferenceRequest = serde_json::from_str(&req_json)?;
    assert_eq!(request, decoded_req);
    Ok(())
}

#[test]
fn engine_installer_contracts_roundtrip_and_rank_backends() -> Result<(), Box<dyn Error>> {
    let nvidia_hw = HardwareProfile {
        total_system_ram_bytes: 32_000_000_000,
        available_system_ram_bytes: 16_000_000_000,
        cpu_cores: 8,
        gpus: vec![GpuDevice {
            index: 0,
            name: "RTX 4070".to_owned(),
            vendor: GpuVendor::Nvidia,
            total_vram_bytes: 12_000_000_000,
            free_vram_bytes: 10_000_000_000,
        }],
    };
    assert_eq!(
        EngineBackend::candidate_order(Some(&nvidia_hw), None),
        vec![
            EngineBackend::Vulkan,
            EngineBackend::Cuda,
            EngineBackend::Cpu
        ]
    );
    assert_eq!(EngineBackend::recommended_for(None), EngineBackend::Cpu);

    let progress = EngineInstallProgress {
        phase: EngineInstallPhase::Downloading,
        release_tag: Some("b8123".to_owned()),
        asset_name: Some("llama-b8123-bin-ubuntu-vulkan-x64.tar.gz".to_owned()),
        backend: EngineBackend::Vulkan,
        downloaded_bytes: 12_000_000,
        total_bytes: Some(36_000_000),
        speed_bps: 24_000_000,
        installed_binary_path: None,
        version_output: None,
        error: None,
    };
    let p_json = serde_json::to_string(&progress)?;
    assert_eq!(
        progress,
        serde_json::from_str::<EngineInstallProgress>(&p_json)?
    );
    Ok(())
}

#[test]
fn api_server_commands_and_logs_roundtrip_and_validate() -> Result<(), Box<dyn Error>> {
    let cmds = vec![
        AppCommand::InstallEngine {
            backend: Some(EngineBackend::Vulkan),
        },
        AppCommand::StartApiServer {
            config: ApiServerConfig::default(),
        },
        AppCommand::StopApiServer,
    ];
    assert_eq!(
        cmds,
        serde_json::from_str::<Vec<AppCommand>>(&serde_json::to_string(&cmds)?)?
    );

    let cfg = ApiServerConfig::default();
    assert_eq!(cfg.port, DEFAULT_API_SERVER_PORT);
    cfg.validate()?;
    let bad_cfg = ApiServerConfig {
        api_key: Some("bad\r\nheader".to_owned()),
        ..ApiServerConfig::default()
    };
    assert!(matches!(bad_cfg.validate(), Err(CoreError::Validation(_))));

    let status = ApiServerStatus::default();
    assert_eq!(
        status,
        serde_json::from_str::<ApiServerStatus>(&serde_json::to_string(&status)?)?
    );
    let log = ApiRequestLog {
        timestamp_unix_ms: 1_700_000_000_123,
        method: "POST".to_owned(),
        path: "/v1/chat/completions".to_owned(),
        model: Some("qwen2.5-7b".to_owned()),
        status: 200,
        latency_ms: 145,
        tokens_per_second: Some(72.5),
    };
    assert_eq!(
        log,
        serde_json::from_str::<ApiRequestLog>(&serde_json::to_string(&log)?)?
    );
    Ok(())
}
