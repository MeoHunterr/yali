use yali_core::{CoreError, GgufMetadata, HardwareProfile, OffloadPlan};

use crate::HardwareResult;

const OS_VRAM_HEADROOM_BYTES: u64 = 512 * 1024 * 1024;
const COMPUTE_BUFFER_BYTES: u64 = 256 * 1024 * 1024;
const MIN_ESTIMATED_HIDDEN_DIM: u128 = 512;

pub fn plan_offload(
    profile: &HardwareProfile,
    metadata: &GgufMetadata,
    context_length: u32,
) -> HardwareResult<OffloadPlan> {
    profile.validate()?;
    metadata.validate()?;
    if context_length == 0 {
        return Err(CoreError::Validation(
            "context_length must be greater than zero".to_owned(),
        ));
    }

    let usable_vram = profile
        .free_vram_bytes()
        .saturating_sub(OS_VRAM_HEADROOM_BYTES);
    if profile.gpus.is_empty() || usable_vram <= COMPUTE_BUFFER_BYTES {
        return Ok(OffloadPlan {
            n_gpu_layers: 0,
            total_layers: metadata.block_count,
            estimated_vram_bytes: 0,
            fits_entirely_in_vram: false,
        });
    }

    let kv_bytes_per_layer = estimate_kv_bytes_per_layer(
        metadata.parameter_count,
        metadata.block_count,
        context_length,
    );
    let total_kv_bytes = kv_bytes_per_layer.saturating_mul(u64::from(metadata.block_count));
    let full_vram_bytes = COMPUTE_BUFFER_BYTES
        .saturating_add(metadata.file_size_bytes)
        .saturating_add(total_kv_bytes);

    if full_vram_bytes <= usable_vram {
        let plan = OffloadPlan {
            n_gpu_layers: metadata.block_count,
            total_layers: metadata.block_count,
            estimated_vram_bytes: full_vram_bytes,
            fits_entirely_in_vram: true,
        };
        plan.validate()?;
        return Ok(plan);
    }

    compute_partial_plan(usable_vram, metadata, kv_bytes_per_layer)
}

fn compute_partial_plan(
    usable_vram: u64,
    metadata: &GgufMetadata,
    kv_bytes_per_layer: u64,
) -> HardwareResult<OffloadPlan> {
    let weight_bytes_per_layer = metadata
        .file_size_bytes
        .div_ceil(u64::from(metadata.block_count));
    let total_bytes_per_layer = weight_bytes_per_layer
        .saturating_add(kv_bytes_per_layer)
        .max(1);
    let layer_budget = usable_vram.saturating_sub(COMPUTE_BUFFER_BYTES);
    let max_partial_layers = metadata.block_count.saturating_sub(1);
    let raw_layers = u32::try_from(layer_budget / total_bytes_per_layer).unwrap_or(u32::MAX);
    let n_gpu_layers = raw_layers.min(max_partial_layers);
    let estimated_vram_bytes = if n_gpu_layers == 0 {
        0
    } else {
        COMPUTE_BUFFER_BYTES
            .saturating_add(u64::from(n_gpu_layers).saturating_mul(total_bytes_per_layer))
    };

    let plan = OffloadPlan {
        n_gpu_layers,
        total_layers: metadata.block_count,
        estimated_vram_bytes,
        fits_entirely_in_vram: false,
    };
    plan.validate()?;
    Ok(plan)
}

pub fn estimate_manual_offload(
    metadata: Option<&GgufMetadata>,
    hardware: Option<&HardwareProfile>,
    context_length: u32,
    fallback_total_layers: u32,
    requested_layers: u32,
) -> OffloadPlan {
    let total_layers = metadata.map_or(fallback_total_layers, |m| m.block_count);
    let n_gpu_layers = requested_layers.min(total_layers);
    let Some(meta) = metadata else {
        return OffloadPlan {
            n_gpu_layers,
            total_layers,
            estimated_vram_bytes: 0,
            fits_entirely_in_vram: false,
        };
    };

    let kv_per_layer = estimate_kv_bytes_per_layer(
        meta.parameter_count,
        meta.block_count,
        context_length.max(1),
    );
    let weight_per_layer = meta
        .file_size_bytes
        .div_ceil(u64::from(meta.block_count.max(1)));
    let estimated_vram_bytes = match n_gpu_layers {
        0 => 0,
        n if n == total_layers => COMPUTE_BUFFER_BYTES
            .saturating_add(meta.file_size_bytes)
            .saturating_add(kv_per_layer.saturating_mul(u64::from(meta.block_count))),
        n => COMPUTE_BUFFER_BYTES.saturating_add(
            u64::from(n).saturating_mul(weight_per_layer.saturating_add(kv_per_layer)),
        ),
    };
    let usable_vram = hardware.filter(|h| !h.gpus.is_empty()).map_or(0, |h| {
        h.free_vram_bytes().saturating_sub(OS_VRAM_HEADROOM_BYTES)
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

fn estimate_kv_bytes_per_layer(parameter_count: u64, block_count: u32, context_length: u32) -> u64 {
    // Standard SwiGLU/GQA transformer blocks hold ~12 * d_model^2 parameters per layer.
    // Approximating FP16 K+V cache with a 2x GQA compression ratio gives ~2 * d_model bytes/token/layer.
    let denom = 12_u128.saturating_mul(u128::from(block_count)).max(1);
    let estimated_hidden_dim = (u128::from(parameter_count) / denom)
        .isqrt()
        .max(MIN_ESTIMATED_HIDDEN_DIM);
    let kv_bytes = 2_u128
        .saturating_mul(estimated_hidden_dim)
        .saturating_mul(u128::from(context_length));
    u64::try_from(kv_bytes).unwrap_or(u64::MAX)
}
