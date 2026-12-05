use std::fs::File;
use std::io::Read;
use std::path::Path;

use yali_core::{CoreError, FitVerdict, GgufMetadata, HardwareProfile, OffloadPlan};

use crate::HardwareResult;
use crate::planner::plan_offload;

const GGUF_MAGIC: [u8; 4] = *b"GGUF";
const MAX_TENSOR_COUNT: u64 = 1_000_000;
const MAX_KV_COUNT: u64 = 65_536;
const OS_VRAM_HEADROOM_BYTES: u64 = 512 * 1024 * 1024;
const COMPUTE_BUFFER_BYTES: u64 = 256 * 1024 * 1024;
const DEFAULT_EVAL_CONTEXT: u32 = 4096;

#[derive(Debug, Clone, Copy)]
pub struct QuantFitInput<'a> {
    pub weight_bytes: u64,
    pub mmproj_bytes: u64,
    pub quant_label: &'a str,
    pub architecture: Option<&'a str>,
    pub parameter_count: Option<u64>,
    pub context_length: Option<u32>,
}

pub fn verify_gguf_magic_file(path: &Path) -> HardwareResult<u32> {
    let file = File::open(path).map_err(|err| {
        CoreError::Hardware(format!(
            "failed to open gguf file {}: {err}",
            path.display()
        ))
    })?;
    verify_gguf_magic(file)
}

pub fn verify_gguf_magic<R: Read>(mut reader: R) -> HardwareResult<u32> {
    let mut header = [0_u8; 24];
    reader
        .read_exact(&mut header)
        .map_err(|err| CoreError::Validation(format!("truncated gguf preamble header: {err}")))?;
    if header[..4] != GGUF_MAGIC {
        return Err(CoreError::Validation("invalid gguf magic bytes".to_owned()));
    }
    let version = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    if version != 2 && version != 3 {
        return Err(CoreError::Validation(format!(
            "unsupported gguf version: {version}"
        )));
    }
    let tensor_count = u64::from_le_bytes([
        header[8], header[9], header[10], header[11], header[12], header[13], header[14],
        header[15],
    ]);
    if tensor_count > MAX_TENSOR_COUNT {
        return Err(CoreError::Validation(format!(
            "gguf tensor_count {tensor_count} exceeds limit {MAX_TENSOR_COUNT}"
        )));
    }
    let kv_count = u64::from_le_bytes([
        header[16], header[17], header[18], header[19], header[20], header[21], header[22],
        header[23],
    ]);
    if kv_count > MAX_KV_COUNT {
        return Err(CoreError::Validation(format!(
            "gguf metadata_kv_count {kv_count} exceeds limit {MAX_KV_COUNT}"
        )));
    }
    Ok(version)
}

pub fn inspect_quant_fit(
    profile: &HardwareProfile,
    input: QuantFitInput<'_>,
) -> HardwareResult<(FitVerdict, u64)> {
    profile.validate()?;
    if input.weight_bytes == 0 {
        return Err(CoreError::Validation(
            "weight_bytes must be greater than zero".to_owned(),
        ));
    }
    let metadata = build_estimated_metadata(input);
    let plan = plan_offload(profile, &metadata, metadata.context_length)?;
    let total_bytes = input.weight_bytes.saturating_add(input.mmproj_bytes);
    let usable_vram = profile
        .free_vram_bytes()
        .saturating_sub(OS_VRAM_HEADROOM_BYTES);

    let adjusted_plan = OffloadPlan {
        n_gpu_layers: plan.n_gpu_layers,
        total_layers: plan.total_layers,
        estimated_vram_bytes: if plan.n_gpu_layers == 0 {
            0
        } else {
            plan.estimated_vram_bytes.saturating_add(input.mmproj_bytes)
        },
        fits_entirely_in_vram: plan.fits_entirely_in_vram
            && plan.estimated_vram_bytes.saturating_add(input.mmproj_bytes) <= usable_vram,
    };
    let verdict = FitVerdict::evaluate(profile, total_bytes, Some(&adjusted_plan));
    let reported_vram = match verdict {
        FitVerdict::FitsInVram | FitVerdict::PartialGpuOffload => {
            adjusted_plan.estimated_vram_bytes
        }
        FitVerdict::FitsInSystemRam => 0,
        FitVerdict::LikelyTooLarge => COMPUTE_BUFFER_BYTES.saturating_add(total_bytes),
    };
    Ok((verdict, reported_vram))
}

fn build_estimated_metadata(input: QuantFitInput<'_>) -> GgufMetadata {
    let bpw_x100 = estimate_bpw_x100(input.quant_label);
    let parameter_count = input.parameter_count.filter(|&c| c > 0).unwrap_or_else(|| {
        let est = (u128::from(input.weight_bytes) * 800) / u128::from(bpw_x100);
        u64::try_from(est).unwrap_or(u64::MAX).max(1)
    });
    let eval_ctx = input
        .context_length
        .filter(|&c| c > 0)
        .map_or(DEFAULT_EVAL_CONTEXT, |c| c.min(DEFAULT_EVAL_CONTEXT));
    GgufMetadata {
        architecture: input
            .architecture
            .filter(|a| !a.trim().is_empty())
            .unwrap_or("llama")
            .to_owned(),
        parameter_count,
        quantization: if input.quant_label.trim().is_empty() {
            "Q4_K_M".to_owned()
        } else {
            input.quant_label.to_owned()
        },
        block_count: estimate_block_count(parameter_count),
        context_length: eval_ctx,
        file_size_bytes: input.weight_bytes,
    }
}

fn estimate_bpw_x100(quant_label: &str) -> u32 {
    let upper = quant_label.to_ascii_uppercase();
    if upper.contains("F32") {
        3200
    } else if upper.contains("F16") || upper.contains("BF16") {
        1600
    } else if upper.contains("Q8") {
        850
    } else if upper.contains("Q6") {
        656
    } else if upper.contains("Q5") {
        565
    } else if upper.contains("IQ4") || upper.contains("Q4") {
        485
    } else if upper.contains("IQ3") || upper.contains("Q3") {
        370
    } else if upper.contains("IQ2") || upper.contains("Q2") || upper.contains("TQ2") {
        260
    } else if upper.contains("IQ1") || upper.contains("TQ1") {
        175
    } else {
        485
    }
}

const fn estimate_block_count(parameter_count: u64) -> u32 {
    if parameter_count <= 2_000_000_000 {
        24
    } else if parameter_count <= 5_000_000_000 {
        28
    } else if parameter_count <= 10_000_000_000 {
        32
    } else if parameter_count <= 20_000_000_000 {
        48
    } else if parameter_count <= 40_000_000_000 {
        64
    } else {
        80
    }
}
