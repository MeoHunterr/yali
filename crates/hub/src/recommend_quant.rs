use yali_core::{FitVerdict, HardwareProfile, QuantOption};

const GIB_F64: f64 = 1024.0 * 1024.0 * 1024.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecommendedQuant {
    pub quant_label: String,
    pub fit_verdict: FitVerdict,
    pub total_bytes: u64,
    pub estimated_vram_bytes: u64,
    pub gpu_name: Option<String>,
    pub fit_badge: String,
    pub reason: String,
}

/// Picks the single best quantization for the user's primary GPU VRAM and system RAM.
pub fn recommend_quant_for_hardware(
    options: &[QuantOption],
    hardware: Option<&HardwareProfile>,
) -> Option<RecommendedQuant> {
    if options.is_empty() {
        return None;
    }
    let scored: Vec<(&QuantOption, FitVerdict)> = options
        .iter()
        .map(|opt| (opt, effective_verdict(opt, hardware)))
        .collect();

    let (best, verdict) = pick_best_candidate(&scored)?;
    let gpu_name = hardware
        .and_then(HardwareProfile::primary_gpu)
        .map(|g| g.name.clone());
    let fit_badge = match verdict {
        FitVerdict::FitsInVram => "Full GPU offload",
        FitVerdict::PartialGpuOffload => "Partial GPU offload",
        FitVerdict::FitsInSystemRam => "System RAM",
        FitVerdict::LikelyTooLarge => "Exceeds memory",
    }
    .to_owned();
    let reason = build_reason(&best.quant_label, verdict, hardware);

    Some(RecommendedQuant {
        quant_label: best.quant_label.clone(),
        fit_verdict: verdict,
        total_bytes: best.total_bytes,
        estimated_vram_bytes: best.estimated_vram_bytes,
        gpu_name,
        fit_badge,
        reason,
    })
}

fn effective_verdict(opt: &QuantOption, hardware: Option<&HardwareProfile>) -> FitVerdict {
    if let Some(hw) = hardware {
        if opt.estimated_vram_bytes > 0 {
            opt.fit_verdict
        } else {
            FitVerdict::evaluate(hw, opt.total_bytes, None)
        }
    } else {
        opt.fit_verdict
    }
}

fn pick_best_candidate<'a>(
    scored: &[(&'a QuantOption, FitVerdict)],
) -> Option<(&'a QuantOption, FitVerdict)> {
    let full_vram: Vec<_> = scored
        .iter()
        .copied()
        .filter(|(_, v)| *v == FitVerdict::FitsInVram)
        .collect();
    if let Some(&(best, verdict)) = full_vram.iter().max_by(|(a, _), (b, _)| {
        full_vram_quality_rank(&a.quant_label)
            .cmp(&full_vram_quality_rank(&b.quant_label))
            .then_with(|| a.total_bytes.cmp(&b.total_bytes))
            .then_with(|| b.quant_label.cmp(&a.quant_label))
    }) {
        return Some((best, verdict));
    }

    for target in [FitVerdict::PartialGpuOffload, FitVerdict::FitsInSystemRam] {
        let tier: Vec<_> = scored
            .iter()
            .copied()
            .filter(|(_, v)| *v == target)
            .collect();
        if let Some(&(best, verdict)) = tier.iter().max_by(|(a, _), (b, _)| {
            balanced_offload_rank(&a.quant_label)
                .cmp(&balanced_offload_rank(&b.quant_label))
                .then_with(|| b.total_bytes.cmp(&a.total_bytes))
                .then_with(|| b.quant_label.cmp(&a.quant_label))
        }) {
            return Some((best, verdict));
        }
    }

    scored.iter().copied().min_by(|(a, _), (b, _)| {
        a.total_bytes
            .cmp(&b.total_bytes)
            .then_with(|| a.quant_label.cmp(&b.quant_label))
    })
}

fn canonical_quant_key(label: &str) -> String {
    let base = label.split(" (").next().unwrap_or(label).trim();
    base.to_ascii_uppercase()
}

fn full_vram_quality_rank(label: &str) -> u16 {
    let key = canonical_quant_key(label);
    let stripped = key.strip_prefix("UD-").unwrap_or(&key);
    let exact_bonus = u16::from(!key.starts_with("UD-"));
    let base = match stripped {
        "Q8_0" => 100,
        "Q6_K" => 94,
        "Q6_K_L" | "Q6_K_XL" => 91,
        "Q5_K_M" => 86,
        "Q5_K_XL" => 84,
        "Q5_K_S" | "Q5_1" | "Q5_0" => 81,
        "Q4_K_M" => 78,
        "Q4_K_XL" => 76,
        "Q4_K_S" => 73,
        "IQ4_NL" => 72,
        "IQ4_XS" => 70,
        "Q4_1" | "Q4_0" => 68,
        "F16" | "BF16" | "FP16" => 62,
        "Q3_K_L" => 56,
        "Q3_K_M" => 54,
        "Q3_K_XL" => 52,
        "Q3_K_S" | "IQ3_M" => 48,
        "IQ3_XS" | "IQ3_S" | "IQ3_XXS" => 44,
        "Q2_K_L" | "Q2_K" | "Q2_K_XL" | "Q2_K_S" => 34,
        "IQ2_M" | "IQ2_S" | "IQ2_XS" | "IQ2_XXS" | "TQ2_0" => 26,
        "IQ1_M" | "IQ1_S" | "TQ1_0" => 16,
        "F32" | "FP32" => 10,
        _ => 40,
    };
    base * 2 + exact_bonus
}

fn balanced_offload_rank(label: &str) -> u16 {
    let key = canonical_quant_key(label);
    let stripped = key.strip_prefix("UD-").unwrap_or(&key);
    let exact_bonus = u16::from(!key.starts_with("UD-"));
    let base = match stripped {
        "Q4_K_M" => 100,
        "IQ4_XS" => 94,
        "IQ4_NL" => 92,
        "Q4_K_S" => 90,
        "Q4_K_XL" => 88,
        "Q4_1" | "Q4_0" => 84,
        "Q5_K_M" => 80,
        "Q3_K_M" | "Q3_K_L" => 74,
        "Q5_K_S" | "Q5_K_XL" | "Q5_1" | "Q5_0" => 70,
        "Q3_K_S" | "Q3_K_XL" | "IQ3_M" => 64,
        "Q6_K" | "Q6_K_L" | "Q6_K_XL" => 56,
        "IQ3_XS" | "IQ3_S" | "IQ3_XXS" => 52,
        "Q2_K_L" | "Q2_K" | "Q2_K_XL" | "Q2_K_S" => 44,
        "Q8_0" => 40,
        "IQ2_M" | "IQ2_S" | "IQ2_XS" | "IQ2_XXS" | "TQ2_0" => 34,
        "IQ1_M" | "IQ1_S" | "TQ1_0" => 24,
        "F16" | "BF16" | "FP16" => 18,
        "F32" | "FP32" => 10,
        _ => 48,
    };
    base * 2 + exact_bonus
}

fn build_reason(quant: &str, verdict: FitVerdict, hardware: Option<&HardwareProfile>) -> String {
    let free_vram = hardware.map_or(0, HardwareProfile::primary_free_vram_bytes);
    match verdict {
        FitVerdict::FitsInVram if free_vram > 0 => format!(
            "Highest quality that fits 100% in {:.1} GiB free VRAM for maximum token speed.",
            free_vram as f64 / GIB_F64
        ),
        FitVerdict::FitsInVram => "Fits 100% in GPU VRAM for maximum speed and quality.".to_owned(),
        FitVerdict::PartialGpuOffload => format!(
            "Best quality-to-speed balance ({quant}) with partial GPU + system RAM offload."
        ),
        FitVerdict::FitsInSystemRam => {
            if hardware.is_some_and(|h| !h.gpus.is_empty()) {
                format!("Exceeds GPU VRAM — {quant} offers the best balance in system RAM.")
            } else {
                format!("Best quality-to-speed balance ({quant}) for CPU inference in system RAM.")
            }
        }
        FitVerdict::LikelyTooLarge => {
            "Smallest available quantization, but may exceed your available VRAM and system RAM."
                .to_owned()
        }
    }
}
