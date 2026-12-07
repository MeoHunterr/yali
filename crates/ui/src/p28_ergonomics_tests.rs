use tokio::sync::mpsc;
use yali_core::{
    AppCommand, BackendKind, GgufMetadata, GpuDevice, GpuVendor, HardwareProfile, KvCacheQuant,
    MessageId, ModelDescriptor, OffloadPlan,
};

use crate::message::{CoordinatorCommand, CoordinatorEvent, UiMessage};
use crate::state::AppState;
use crate::studio_sampling::{clamp_ctx_size, snap_ctx_step};

fn gguf_meta(arch: &str, ctx: u32, layers: u32) -> GgufMetadata {
    GgufMetadata {
        architecture: arch.to_owned(),
        quantization: "Q4_K_M".to_owned(),
        parameter_count: 4_000_000_000,
        context_length: ctx,
        block_count: layers,
        file_size_bytes: 2_600_000_000,
        kv_head_count: Some(4),
        kv_key_length: Some(128),
        kv_value_length: Some(128),
    }
}

fn local_model(id: &str, name: &str, arch: &str, ctx: u32, layers: u32) -> ModelDescriptor {
    ModelDescriptor {
        id: id.to_owned(),
        display_name: name.to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: format!("/tmp/{id}.gguf"),
        gguf: Some(gguf_meta(arch, ctx, layers)),
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: false,
    }
}

fn rtx_8gb() -> HardwareProfile {
    HardwareProfile {
        cpu_cores: 16,
        total_system_ram_bytes: 32 * 1024 * 1024 * 1024,
        available_system_ram_bytes: 20 * 1024 * 1024 * 1024,
        gpus: vec![GpuDevice {
            index: 0,
            name: "NVIDIA GeForce RTX 4060".to_owned(),
            vendor: GpuVendor::Nvidia,
            total_vram_bytes: 8 * 1024 * 1024 * 1024,
            free_vram_bytes: 7 * 1024 * 1024 * 1024,
        }],
    }
}

fn drain(rx: &mut mpsc::UnboundedReceiver<CoordinatorCommand>) -> Vec<CoordinatorCommand> {
    let mut out = Vec::new();
    while let Ok(cmd) = rx.try_recv() {
        out.push(cmd);
    }
    out
}

#[test]
fn ctx_size_slider_snaps_to_512_and_presets_and_input_clamp_to_model_limit() {
    assert_eq!(snap_ctx_step(6912, Some(32_768)), 7168);
    assert_eq!(snap_ctx_step(6900, Some(32_768)), 6656);
    assert_eq!(snap_ctx_step(100, Some(32_768)), 512);
    assert_eq!(clamp_ctx_size(32_768, Some(8_192)), 8_192);
    assert_eq!(clamp_ctx_size(128, Some(8_192)), 512);

    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut state = AppState::with_command_channel(tx);
    state
        .models
        .push(local_model("gemma-8k", "Gemma 3 4B", "gemma3", 8_192, 34));
    state.active_model_id = Some("gemma-8k".to_owned());
    let _ = state.update(UiMessage::NewChat);
    drain(&mut rx);

    let _ = state.update(UiMessage::CtxSizeSliderChanged(6912));
    assert_eq!(state.active_params().context_length, 7168);
    assert_eq!(state.studio.ctx_size_input, "7168");
    assert!(drain(&mut rx).is_empty());

    let _ = state.update(UiMessage::SelectCtxSizePreset(32_768));
    assert_eq!(state.active_params().context_length, 8_192);
    assert_eq!(state.studio.ctx_size_input, "8192");
    assert!(drain(&mut rx).iter().any(|cmd| matches!(
        cmd,
        CoordinatorCommand::Core(AppCommand::UpdateGenerationParams { params, .. })
            if params.context_length == 8_192
    )));

    let _ = state.update(UiMessage::CtxSizeInputChanged("12345".to_owned()));
    let _ = state.update(UiMessage::CommitCtxSizeInput);
    assert_eq!(state.active_params().context_length, 8_192);
    assert_eq!(state.studio.ctx_size_input, "8192");

    let _ = state.update(UiMessage::CtxSizeInputChanged("200".to_owned()));
    let _ = state.update(UiMessage::CommitCtxSizeInput);
    assert_eq!(state.active_params().context_length, 512);
    assert_eq!(state.studio.ctx_size_input, "512");
}

#[test]
fn server_snippet_selector_prefers_chat_gguf_over_asr_and_embedding_models() {
    let mut state = AppState::default();
    let asr = local_model("Qwen3-ASR-1.7B-Q8_0", "Qwen3-ASR-1.7B", "qwen3a", 4096, 28);
    let whisper = local_model("whisper-large-v3", "Whisper Large v3", "whisper", 1500, 32);
    let embed = local_model("bge-m3-embed-Q8_0", "BGE M3 Embed", "bert", 8192, 24);
    let gemma = local_model("gemma-3-4b-it-Q4_K_M", "Gemma 3 4B", "gemma3", 32_768, 34);
    let qwen_chat = local_model("Qwen3-8B-Q4_K_M", "Qwen3 8B", "qwen3", 32_768, 36);

    state.models = vec![
        asr.clone(),
        whisper.clone(),
        embed,
        gemma,
        qwen_chat.clone(),
    ];
    state.active_model_id = Some(asr.id.clone());
    assert_eq!(
        state.preferred_server_model_id(),
        Some("gemma-3-4b-it-Q4_K_M")
    );

    state.active_model_id = Some(qwen_chat.id);
    assert_eq!(state.preferred_server_model_id(), Some("Qwen3-8B-Q4_K_M"));

    state.models = vec![asr, whisper];
    state.active_model_id = None;
    assert_eq!(
        state.preferred_server_model_id(),
        Some("Qwen3-ASR-1.7B-Q8_0")
    );
}

#[test]
fn hover_state_scroll_pill_and_library_toggles() -> anyhow::Result<()> {
    let mut state = AppState::default();
    let m1 = MessageId::new("m1")?;
    let m2 = MessageId::new("m2")?;
    let _ = state.update(UiMessage::HoverMessage(m1.clone()));
    assert_eq!(state.layout.hovered_message_id.as_ref(), Some(&m1));
    let _ = state.update(UiMessage::HoverMessage(m2.clone()));
    let _ = state.update(UiMessage::UnhoverMessage(m1));
    assert_eq!(state.layout.hovered_message_id.as_ref(), Some(&m2));
    let _ = state.update(UiMessage::UnhoverMessage(m2));
    assert!(state.layout.hovered_message_id.is_none());

    let _ = state.update(UiMessage::ChatFeedScrolled {
        pinned_to_bottom: false,
        show_scroll_to_bottom: true,
    });
    assert!(state.layout.show_scroll_to_bottom && !state.layout.chat_pinned_to_bottom);
    let _ = state.update(UiMessage::ScrollChatToBottom);
    assert!(!state.layout.show_scroll_to_bottom && state.layout.chat_pinned_to_bottom);

    assert!(!state.layout.runtime_panel_expanded && !state.layout.import_gguf_open);
    let _ = state.update(UiMessage::ToggleRuntimePanel);
    let _ = state.update(UiMessage::ToggleImportGguf);
    assert!(state.layout.runtime_panel_expanded && state.layout.import_gguf_open);
    Ok(())
}

fn seed_preload_state() -> (AppState, mpsc::UnboundedReceiver<CoordinatorCommand>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let mut state = AppState::with_command_channel(tx);
    state.hardware = Some(rtx_8gb());
    let model = local_model("gemma-3-4b", "Gemma 3 4B", "gemma3", 32_768, 34);
    state.models.push(model.clone());
    state.offload_plans.insert(
        model.id,
        OffloadPlan {
            n_gpu_layers: 35,
            total_layers: 35,
            estimated_vram_bytes: 3_200_000_000,
            fits_entirely_in_vram: true,
        },
    );
    let _ = state.update(UiMessage::NewChat);
    (state, rx)
}

#[test]
fn preload_configurator_syncs_spec_and_tracks_loading() -> anyhow::Result<()> {
    let (mut state, mut rx) = seed_preload_state();
    let _ = state.update(UiMessage::ToggleModelSwitcher);
    let _ = state.update(UiMessage::SelectPreloadModel("gemma-3-4b".to_owned()));
    assert!(state.layout.model_switcher_open && state.preload.draft.is_some());

    let _ = state.update(UiMessage::PreloadCtxSelected(16_384));
    let _ = state.update(UiMessage::PreloadGpuLayersChanged(24));
    let _ = state.update(UiMessage::PreloadKvCacheSelected(KvCacheQuant::Q8_0));
    let (est_plan, _) = state
        .preload_vram_estimate()
        .ok_or_else(|| anyhow::anyhow!("missing preload vram estimate"))?;
    assert_eq!(est_plan.n_gpu_layers, 24);

    drain(&mut rx);
    let _ = state.update(UiMessage::ConfirmPreloadModel);
    assert!(!state.layout.model_switcher_open && state.preload.draft.is_none());
    assert_eq!(state.active_params().context_length, 16_384);
    assert_eq!(state.active_params().kv_cache_quant, KvCacheQuant::Q8_0);
    assert!(state.active_params().flash_attention);
    assert_eq!(
        state
            .offload_plans
            .get("gemma-3-4b")
            .map(|p| p.n_gpu_layers),
        Some(24)
    );
    let loading = state
        .layout
        .loading_model
        .clone()
        .ok_or_else(|| anyhow::anyhow!("loading status pill missing"))?;
    assert!(drain(&mut rx).iter().any(|c| matches!(
        c,
        CoordinatorCommand::LoadLocalModel {
            model_id,
            ctx_size: 16_384,
            flash_attention: true,
            kv_cache_quant: KvCacheQuant::Q8_0,
            offload_plan: Some(plan),
            ..
        } if model_id == "gemma-3-4b" && plan.n_gpu_layers == 24
    )));

    let _ = state.update(UiMessage::Coordinator(
        CoordinatorEvent::ModelLoadFinished {
            model_id: "gemma-3-4b".to_owned(),
            display_name: "Gemma 3 4B".to_owned(),
            load_seq: loading.load_seq,
            error: None,
        },
    ));
    assert!(state.layout.loading_model.is_none());
    assert!(
        drain(&mut rx)
            .iter()
            .any(|c| matches!(c, CoordinatorCommand::Core(AppCommand::ProbeHardware)))
    );
    Ok(())
}
