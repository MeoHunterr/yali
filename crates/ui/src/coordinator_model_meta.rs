use std::path::Path;

use yali_core::{BackendKind, GgufMetadata, HardwareProfile, ModelDescriptor, OffloadPlan};
use yali_hardware::plan_offload_with_mmproj;

use crate::coordinator_mmproj::DetectedMmproj;

pub(crate) fn build_registered_gguf_model(
    path: String,
    detected_mmproj: Option<DetectedMmproj>,
    display_name: Option<String>,
    supports_reasoning: bool,
    context_length: u32,
    gguf: GgufMetadata,
    hardware: Option<&HardwareProfile>,
) -> (ModelDescriptor, OffloadPlan) {
    build_registered_gguf_model_with_id(
        None,
        path,
        detected_mmproj,
        display_name,
        supports_reasoning,
        context_length,
        gguf,
        hardware,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_registered_gguf_model_with_id(
    explicit_id: Option<String>,
    path: String,
    detected_mmproj: Option<DetectedMmproj>,
    display_name: Option<String>,
    supports_reasoning: bool,
    context_length: u32,
    gguf: GgufMetadata,
    hardware: Option<&HardwareProfile>,
) -> (ModelDescriptor, OffloadPlan) {
    let stem = Path::new(&path)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("local-gguf")
        .to_owned();
    let id = explicit_id.unwrap_or_else(|| stem.clone());
    let name = display_name.unwrap_or_else(|| stem.clone());
    let supports_vision = detected_mmproj
        .as_ref()
        .is_some_and(|m| m.has_vision_encoder);
    let mmproj_bytes = detected_mmproj
        .as_ref()
        .filter(|m| m.has_vision_encoder)
        .map_or(0, |m| m.file_size_bytes);
    let mmproj_path = detected_mmproj.map(|m| m.path);
    let plan = hardware
        .and_then(|hw| {
            plan_offload_with_mmproj(hw, &gguf, context_length.max(1), mmproj_bytes).ok()
        })
        .unwrap_or(OffloadPlan {
            n_gpu_layers: 0,
            total_layers: gguf.block_count.saturating_add(1),
            estimated_vram_bytes: 0,
            fits_entirely_in_vram: false,
        });
    let non_chat = is_non_chat_name(&stem.to_ascii_lowercase());
    let model = ModelDescriptor {
        id,
        display_name: name,
        backend: BackendKind::LlamaServerLocal,
        location: path,
        gguf: Some(gguf),
        supports_vision: !non_chat && supports_vision,
        mmproj_path,
        supports_reasoning: !non_chat && (supports_reasoning || infer_reasoning_flag(&stem)),
    };
    (model, plan)
}

pub(crate) fn is_non_chat_name(lower: &str) -> bool {
    lower.contains("-asr")
        || lower.contains("_asr")
        || lower.contains("whisper")
        || lower.contains("embed")
        || lower.contains("rerank")
        || lower.contains("bge-")
}

pub(crate) fn infer_reasoning_flag(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if is_non_chat_name(&lower) {
        return false;
    }
    lower.contains("deepseek-r1")
        || lower.contains("qwq")
        || lower.contains("qwen3")
        || lower.contains("glm-z1")
        || lower.contains("thinking")
        || lower.contains("reason")
}

pub(crate) fn infer_vision_flag(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if is_non_chat_name(&lower) {
        return false;
    }
    lower.contains("gpt-4o")
        || lower.contains("gpt-4.1")
        || lower.contains("claude-3")
        || lower.contains("gemini")
        || lower.contains("llava")
        || lower.contains("-vl")
        || lower.contains("vision")
        || lower.contains("pixtral")
        || is_gemma3_vision_variant(&lower)
}

fn is_gemma3_vision_variant(lower: &str) -> bool {
    if !(lower.contains("gemma-3") || lower.contains("gemma3")) {
        return false;
    }
    if lower.contains("1b") || lower.contains("270m") {
        return false;
    }
    lower.contains("4b")
        || lower.contains("12b")
        || lower.contains("27b")
        || lower == "gemma3"
        || lower == "gemma3:latest"
}
