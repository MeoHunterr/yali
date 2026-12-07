use yali_core::{CoreError, GgufMetadata, HardwareProfile, KvCacheQuant, OffloadPlan};

use crate::HardwareResult;

const OS_VRAM_HEADROOM_BYTES: u64 = 512 * 1024 * 1024;
const MIN_COMPUTE_BUFFER_BYTES: u64 = 64 * 1024 * 1024;
const MAX_COMPUTE_BUFFER_BYTES: u64 = 256 * 1024 * 1024;
const MMPROJ_COMPUTE_BUFFER_BYTES: u64 = 192 * 1024 * 1024;
const MIN_ESTIMATED_HIDDEN_DIM: u128 = 512;

pub const fn mmproj_vram_overhead(mmproj_bytes: u64) -> u64 {
    if mmproj_bytes == 0 {
        0
    } else {
        mmproj_bytes.saturating_add(MMPROJ_COMPUTE_BUFFER_BYTES)
    }
}

pub fn plan_offload(
    profile: &HardwareProfile,
    metadata: &GgufMetadata,
    context_length: u32,
) -> HardwareResult<OffloadPlan> {
    plan_offload_with_options(profile, metadata, context_length, 0, KvCacheQuant::F16)
}

pub fn plan_offload_with_mmproj(
    profile: &HardwareProfile,
    metadata: &GgufMetadata,
    context_length: u32,
    mmproj_bytes: u64,
) -> HardwareResult<OffloadPlan> {
    plan_offload_with_options(
        profile,
        metadata,
        context_length,
        mmproj_bytes,
        KvCacheQuant::F16,
    )
}

pub fn plan_offload_with_options(
    profile: &HardwareProfile,
    metadata: &GgufMetadata,
    context_length: u32,
    mmproj_bytes: u64,
    kv_cache_quant: KvCacheQuant,
) -> HardwareResult<OffloadPlan> {
    profile.validate()?;
    metadata.validate()?;
    if context_length == 0 {
        return Err(CoreError::Validation(
            "context_length must be greater than zero".to_owned(),
        ));
    }

    // Reserve +1 layer beyond `block_count` so full offload includes `output.weight` (`lm_head`).
    let total_layers = metadata.block_count.saturating_add(1);
    let compute_buf = compute_buffer_bytes(metadata.file_size_bytes);
    let mmproj_vram = mmproj_vram_overhead(mmproj_bytes);
    let fixed_vram = compute_buf.saturating_add(mmproj_vram);
    let usable_vram = profile
        .primary_free_vram_bytes()
        .saturating_sub(OS_VRAM_HEADROOM_BYTES);
    if profile.gpus.is_empty() || usable_vram <= fixed_vram {
        return Ok(OffloadPlan {
            n_gpu_layers: 0,
            total_layers,
            estimated_vram_bytes: 0,
            fits_entirely_in_vram: false,
        });
    }

    let kv_bytes_per_layer = estimate_kv_bytes_per_layer(metadata, context_length, kv_cache_quant);
    let total_kv_bytes = kv_bytes_per_layer.saturating_mul(u64::from(metadata.block_count));
    let full_vram_bytes = fixed_vram
        .saturating_add(metadata.file_size_bytes)
        .saturating_add(total_kv_bytes);

    if full_vram_bytes <= usable_vram {
        let plan = OffloadPlan {
            n_gpu_layers: total_layers,
            total_layers,
            estimated_vram_bytes: full_vram_bytes,
            fits_entirely_in_vram: true,
        };
        plan.validate()?;
        return Ok(plan);
    }

    compute_partial_plan(
        usable_vram,
        fixed_vram,
        total_layers,
        metadata,
        kv_bytes_per_layer,
    )
}

fn compute_partial_plan(
    usable_vram: u64,
    fixed_vram: u64,
    total_layers: u32,
    metadata: &GgufMetadata,
    kv_bytes_per_layer: u64,
) -> HardwareResult<OffloadPlan> {
    let weight_bytes_per_layer = metadata
        .file_size_bytes
        .div_ceil(u64::from(total_layers.max(1)));
    let total_bytes_per_layer = weight_bytes_per_layer
        .saturating_add(kv_bytes_per_layer)
        .max(1);
    let layer_budget = usable_vram.saturating_sub(fixed_vram);
    let max_partial_layers = total_layers.saturating_sub(1);
    let raw_layers = u32::try_from(layer_budget / total_bytes_per_layer).unwrap_or(u32::MAX);
    let n_gpu_layers = raw_layers.min(max_partial_layers);
    let estimated_vram_bytes = if n_gpu_layers == 0 {
        0
    } else {
        fixed_vram.saturating_add(u64::from(n_gpu_layers).saturating_mul(total_bytes_per_layer))
    };

    let plan = OffloadPlan {
        n_gpu_layers,
        total_layers,
        estimated_vram_bytes,
        fits_entirely_in_vram: false,
    };
    plan.validate()?;
    Ok(plan)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ManualOffloadOptions {
    pub context_length: u32,
    pub fallback_total_layers: u32,
    pub requested_layers: u32,
    pub mmproj_bytes: u64,
    pub kv_cache_quant: KvCacheQuant,
}

pub fn estimate_manual_offload(
    metadata: Option<&GgufMetadata>,
    hardware: Option<&HardwareProfile>,
    context_length: u32,
    fallback_total_layers: u32,
    requested_layers: u32,
) -> OffloadPlan {
    estimate_manual_offload_with_options(
        metadata,
        hardware,
        ManualOffloadOptions {
            context_length,
            fallback_total_layers,
            requested_layers,
            mmproj_bytes: 0,
            kv_cache_quant: KvCacheQuant::F16,
        },
    )
}

pub fn estimate_manual_offload_with_mmproj(
    metadata: Option<&GgufMetadata>,
    hardware: Option<&HardwareProfile>,
    context_length: u32,
    fallback_total_layers: u32,
    requested_layers: u32,
    mmproj_bytes: u64,
) -> OffloadPlan {
    estimate_manual_offload_with_options(
        metadata,
        hardware,
        ManualOffloadOptions {
            context_length,
            fallback_total_layers,
            requested_layers,
            mmproj_bytes,
            kv_cache_quant: KvCacheQuant::F16,
        },
    )
}

pub fn estimate_manual_offload_with_options(
    metadata: Option<&GgufMetadata>,
    hardware: Option<&HardwareProfile>,
    options: ManualOffloadOptions,
) -> OffloadPlan {
    let total_layers = metadata.map_or(options.fallback_total_layers, |m| {
        m.block_count.saturating_add(1)
    });
    let n_gpu_layers = options.requested_layers.min(total_layers);
    let Some(meta) = metadata else {
        return OffloadPlan {
            n_gpu_layers,
            total_layers,
            estimated_vram_bytes: 0,
            fits_entirely_in_vram: false,
        };
    };

    let compute_buf = compute_buffer_bytes(meta.file_size_bytes);
    let fixed_vram = compute_buf.saturating_add(mmproj_vram_overhead(options.mmproj_bytes));
    let kv_per_layer =
        estimate_kv_bytes_per_layer(meta, options.context_length.max(1), options.kv_cache_quant);
    let weight_per_layer = meta
        .file_size_bytes
        .div_ceil(u64::from(total_layers.max(1)));
    let estimated_vram_bytes = match n_gpu_layers {
        0 => 0,
        n if n == total_layers => fixed_vram
            .saturating_add(meta.file_size_bytes)
            .saturating_add(kv_per_layer.saturating_mul(u64::from(meta.block_count))),
        n => fixed_vram.saturating_add(
            u64::from(n).saturating_mul(weight_per_layer.saturating_add(kv_per_layer)),
        ),
    };
    let usable_vram = hardware.filter(|h| !h.gpus.is_empty()).map_or(0, |h| {
        h.primary_free_vram_bytes()
            .saturating_sub(OS_VRAM_HEADROOM_BYTES)
    });
    OffloadPlan {
        n_gpu_layers,
        total_layers,
        estimated_vram_bytes,
        fits_entirely_in_vram: total_layers > 0
            && n_gpu_layers == total_layers
            && estimated_vram_bytes <= usable_vram,
    }
}

pub fn estimate_kv_cache_total_bytes(
    metadata: &GgufMetadata,
    context_length: u32,
    kv_cache_quant: KvCacheQuant,
) -> u64 {
    estimate_kv_bytes_per_layer(metadata, context_length.max(1), kv_cache_quant)
        .saturating_mul(u64::from(metadata.block_count))
}

fn compute_buffer_bytes(file_size_bytes: u64) -> u64 {
    // Vulkan/CUDA graph scratch buffers scale gently with weight size (~8%) between 64 MiB and 256 MiB.
    (file_size_bytes / 12).clamp(MIN_COMPUTE_BUFFER_BYTES, MAX_COMPUTE_BUFFER_BYTES)
}

fn estimate_kv_bytes_per_layer(
    metadata: &GgufMetadata,
    context_length: u32,
    kv_cache_quant: KvCacheQuant,
) -> u64 {
    let f16_bytes = if let (Some(kv_heads), Some(k_len)) =
        (metadata.kv_head_count, metadata.kv_key_length)
        && kv_heads > 0
        && k_len > 0
    {
        let v_len = metadata.kv_value_length.filter(|&v| v > 0).unwrap_or(k_len);
        // FP16 KV cache stores 2 bytes per element for K (`kv_heads * k_len`) and V (`kv_heads * v_len`).
        2_u128
            .saturating_mul(u128::from(kv_heads))
            .saturating_mul(u128::from(k_len).saturating_add(u128::from(v_len)))
            .saturating_mul(u128::from(context_length))
    } else {
        // Fallback when GGUF KV head metadata is absent (e.g., Hub pre-download estimates):
        // ~12 * d_model^2 params/layer and 2x GQA compression yields ~2 * d_model bytes/token/layer.
        let denom = 12_u128
            .saturating_mul(u128::from(metadata.block_count))
            .max(1);
        let estimated_hidden_dim = (u128::from(metadata.parameter_count) / denom)
            .isqrt()
            .max(MIN_ESTIMATED_HIDDEN_DIM);
        2_u128
            .saturating_mul(estimated_hidden_dim)
            .saturating_mul(u128::from(context_length))
    };

    let (num, den) = kv_cache_quant.vram_scale_ratio();
    let scaled = f16_bytes.saturating_mul(num).div_ceil(den);
    u64::try_from(scaled).unwrap_or(u64::MAX)
}
