#![allow(clippy::too_many_lines)]

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::sync::mpsc;
use yali_core::{BackendKind, ModelDescriptor};

use crate::coordinator_mmproj::{detect_companion_mmproj, mmproj_matches_model_stem};
use crate::message::{BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent, UiMessage};
use crate::state::AppState;

fn build_gguf_mmproj_bytes(has_vision: bool, has_audio: bool) -> Vec<u8> {
    let mut b = Vec::new();
    let kv_count = 3_u64 + u64::from(has_vision) + u64::from(has_audio);
    b.extend_from_slice(b"GGUF");
    b.extend_from_slice(&3_u32.to_le_bytes());
    b.extend_from_slice(&0_u64.to_le_bytes());
    b.extend_from_slice(&kv_count.to_le_bytes());
    write_kv_str(&mut b, "general.architecture", "clip");
    write_kv_str(&mut b, "general.type", "mmproj");
    write_kv_u32(&mut b, "general.file_type", 32);
    if has_vision {
        write_kv_bool(&mut b, "clip.has_vision_encoder", true);
    }
    if has_audio {
        write_kv_bool(&mut b, "clip.has_audio_encoder", true);
    }
    b
}

fn write_kv_str(buf: &mut Vec<u8>, key: &str, val: &str) {
    buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
    buf.extend_from_slice(key.as_bytes());
    buf.extend_from_slice(&8_u32.to_le_bytes());
    buf.extend_from_slice(&(val.len() as u64).to_le_bytes());
    buf.extend_from_slice(val.as_bytes());
}

fn write_kv_u32(buf: &mut Vec<u8>, key: &str, val: u32) {
    buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
    buf.extend_from_slice(key.as_bytes());
    buf.extend_from_slice(&4_u32.to_le_bytes());
    buf.extend_from_slice(&val.to_le_bytes());
}

fn write_kv_bool(buf: &mut Vec<u8>, key: &str, val: bool) {
    buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
    buf.extend_from_slice(key.as_bytes());
    buf.extend_from_slice(&7_u32.to_le_bytes());
    buf.push(u8::from(val));
}

#[tokio::test]
async fn detect_companion_mmproj_requires_vision_encoder_and_stem_match() -> anyhow::Result<()> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("yali_mmproj_{}_{stamp}", std::process::id()));
    let asr_dir = root.join("asr");
    let multi_dir = root.join("multi");
    fs::create_dir_all(&asr_dir)?;
    fs::create_dir_all(&multi_dir)?;

    let asr_model = asr_dir.join("Qwen3-ASR-1.7B-Q8_0.gguf");
    let asr_mmproj = asr_dir.join("mmproj-Qwen3-ASR-1.7B-BF16.gguf");
    fs::write(&asr_model, b"GGUF")?;
    fs::write(&asr_mmproj, build_gguf_mmproj_bytes(false, true))?;
    let detected_asr = detect_companion_mmproj(&asr_model, None)
        .await
        .map_err(anyhow::Error::msg)?;
    assert!(detected_asr.is_none());

    let gemma_1b = multi_dir.join("gemma-3-1b-it-Q8_0.gguf");
    let qwen_vl = multi_dir.join("Qwen3-VL-8B-Q4_K_M.gguf");
    let qwen_mmproj = multi_dir.join("mmproj-Qwen3-VL-8B-BF16.gguf");
    fs::write(&gemma_1b, b"GGUF")?;
    fs::write(&qwen_vl, b"GGUF")?;
    fs::write(&qwen_mmproj, build_gguf_mmproj_bytes(true, false))?;

    assert!(!mmproj_matches_model_stem(&gemma_1b, &qwen_mmproj));
    assert!(mmproj_matches_model_stem(&qwen_vl, &qwen_mmproj));

    let gemma_detected = detect_companion_mmproj(&gemma_1b, None)
        .await
        .map_err(anyhow::Error::msg)?;
    assert!(gemma_detected.is_none());

    let qwen_detected = detect_companion_mmproj(&qwen_vl, None)
        .await
        .map_err(anyhow::Error::msg)?;
    assert_eq!(
        qwen_detected.as_ref().map(|d| d.path.as_str()),
        Some(qwen_mmproj.to_string_lossy().as_ref())
    );
    assert!(qwen_detected.is_some_and(|d| d.has_vision_encoder));

    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn library_vision_checkbox_can_disable_vision_while_mmproj_path_remains_stored()
-> anyhow::Result<()> {
    let (mut state, _) = AppState::boot();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Ready(tx)));
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Bootstrapped(
        Box::new(BootstrapSnapshot {
            conversations: Vec::new(),
            models: vec![
                ModelDescriptor {
                    id: "vl-local".to_owned(),
                    display_name: "VL Local".to_owned(),
                    backend: BackendKind::LlamaServerLocal,
                    location: "/models/vl.gguf".to_owned(),
                    gguf: None,
                    mmproj_path: Some("/models/mmproj-vl.gguf".to_owned()),
                    supports_reasoning: false,
                    supports_vision: true,
                },
                ModelDescriptor {
                    id: "text-local".to_owned(),
                    display_name: "Text Local".to_owned(),
                    backend: BackendKind::LlamaServerLocal,
                    location: "/models/text.gguf".to_owned(),
                    gguf: None,
                    mmproj_path: None,
                    supports_reasoning: false,
                    supports_vision: false,
                },
            ],
            offload_plans: Vec::new(),
            mmproj_sizes: Vec::new(),
            hardware: None,
            settings: Default::default(),
            downloads: Vec::new(),
            hf_token: None,
            llama_binary_available: true,
            prompt_presets: Vec::new(),
            sampling_profiles: Vec::new(),
            storage_warning: None,
        }),
    )));

    let _ = state.update(UiMessage::ToggleModelVision {
        model_id: "vl-local".to_owned(),
        enabled: false,
    });
    let vl = state
        .models
        .iter()
        .find(|m| m.id == "vl-local")
        .ok_or_else(|| anyhow::anyhow!("missing vl-local"))?;
    assert!(!vl.supports_vision);
    assert!(!vl.is_vision_capable());
    assert_eq!(vl.mmproj_path.as_deref(), Some("/models/mmproj-vl.gguf"));
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::UpdateModelCapabilities {
            supports_vision: false,
            mmproj_path: Some(_),
            ..
        }
    ));

    let _ = state.update(UiMessage::ToggleModelVision {
        model_id: "text-local".to_owned(),
        enabled: true,
    });
    let text = state
        .models
        .iter()
        .find(|m| m.id == "text-local")
        .ok_or_else(|| anyhow::anyhow!("missing text-local"))?;
    assert!(!text.supports_vision);
    assert!(state.toast_for_active_view().is_some());
    Ok(())
}

#[test]
fn manual_offload_slider_clamps_context_and_includes_mmproj_vram() -> anyhow::Result<()> {
    use yali_core::{GgufMetadata, GpuDevice, GpuVendor, HardwareProfile};

    let hw = HardwareProfile {
        total_system_ram_bytes: 32 * 1024 * 1024 * 1024,
        available_system_ram_bytes: 20 * 1024 * 1024 * 1024,
        cpu_cores: 16,
        gpus: vec![GpuDevice {
            index: 0,
            name: "RTX 3070".to_owned(),
            vendor: GpuVendor::Nvidia,
            total_vram_bytes: 8 * 1024 * 1024 * 1024,
            free_vram_bytes: 6 * 1024 * 1024 * 1024,
        }],
    };
    let gguf = GgufMetadata {
        architecture: "qwen3vl".to_owned(),
        parameter_count: 1_700_000_000,
        quantization: "Q8_0".to_owned(),
        block_count: 28,
        context_length: 131_072,
        file_size_bytes: 2_165_000_000,
        kv_head_count: Some(8),
        kv_key_length: Some(128),
        kv_value_length: Some(128),
    };
    let mmproj_bytes = 640 * 1024 * 1024_u64;
    let model = ModelDescriptor {
        id: "vl-131k".to_owned(),
        display_name: "VL 131K".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: "/models/vl.gguf".to_owned(),
        gguf: Some(gguf),
        mmproj_path: Some("/models/mmproj.gguf".to_owned()),
        supports_reasoning: false,
        supports_vision: true,
    };

    let (mut state, _) = AppState::boot();
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Bootstrapped(
        Box::new(BootstrapSnapshot {
            conversations: Vec::new(),
            models: vec![model],
            offload_plans: Vec::new(),
            mmproj_sizes: vec![("vl-131k".to_owned(), mmproj_bytes)],
            hardware: Some(hw),
            settings: Default::default(),
            downloads: Vec::new(),
            hf_token: None,
            llama_binary_available: true,
            prompt_presets: Vec::new(),
            sampling_profiles: Vec::new(),
            storage_warning: None,
        }),
    )));

    let _ = state.update(UiMessage::ModelGpuLayersChanged {
        model_id: "vl-131k".to_owned(),
        n_gpu_layers: 29,
    });
    let with_vision = state
        .offload_plans
        .get("vl-131k")
        .copied()
        .ok_or_else(|| anyhow::anyhow!("missing offload plan"))?;
    assert!(
        with_vision.fits_entirely_in_vram,
        "clamped 4096 ctx + 640 MiB mmproj must fit inside 6 GiB free VRAM"
    );
    assert!(with_vision.estimated_vram_bytes > 3_000_000_000);
    assert!(with_vision.estimated_vram_bytes < 4_500_000_000);

    state.models[0].supports_vision = false;
    let _ = state.update(UiMessage::ModelGpuLayersChanged {
        model_id: "vl-131k".to_owned(),
        n_gpu_layers: 29,
    });
    let without_vision = state
        .offload_plans
        .get("vl-131k")
        .copied()
        .ok_or_else(|| anyhow::anyhow!("missing offload plan"))?;
    assert!(
        with_vision.estimated_vram_bytes > without_vision.estimated_vram_bytes + 600_000_000,
        "vision offload estimate must include mmproj overhead"
    );
    Ok(())
}
