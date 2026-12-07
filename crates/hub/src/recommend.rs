use std::collections::{HashMap, HashSet};

use yali_core::{FitVerdict, HardwareProfile, HubModelSummary, ModelBrand, QuantOption};

use crate::brand::{infer_family_brand, is_official_lab_author};
use crate::family::{
    ModelFamily, deterministic_rotation_jitter, effective_rotation_seed, infer_model_family,
    is_merge_spam, spam_penalty,
};
use crate::modality::is_non_chat_id_or_arch;

const GIB_F64: f64 = 1024.0 * 1024.0 * 1024.0;
pub const MAX_HARDWARE_RECOMMENDATIONS: usize = 6;
pub const MAX_PER_FAMILY_RECOMMENDATIONS: usize = 2;

pub fn estimate_summary_q4_bytes(summary: &HubModelSummary) -> Option<u64> {
    let billions = parse_parameter_billions(summary)?;
    let approx_q4_bytes = (billions * 1_000_000_000.0 * 0.6).round().max(1.0) as u64;
    Some(approx_q4_bytes)
}

pub fn parse_parameter_billions(summary: &HubModelSummary) -> Option<f64> {
    let label = summary.parameter_label.as_deref()?;
    let upper = label.trim().to_ascii_uppercase();
    let (num_str, scale) = if let Some(b) = upper.strip_suffix('B') {
        (b, 1.0_f64)
    } else {
        let m = upper.strip_suffix('M')?;
        (m, 0.001_f64)
    };
    let count = if let Some((experts, per_expert)) = num_str.split_once('X') {
        experts.parse::<f64>().ok()? * per_expert.parse::<f64>().ok()?
    } else {
        num_str.parse::<f64>().ok()?
    };
    (count.is_finite() && count > 0.0).then_some(count * scale)
}

pub fn recommend_models_for_hardware<'a>(
    candidates: &'a [HubModelSummary],
    hardware: Option<&HardwareProfile>,
) -> Vec<&'a HubModelSummary> {
    recommend_models_for_hardware_with_seed(candidates, hardware, effective_rotation_seed(0))
}

pub fn recommend_models_for_hardware_with_seed<'a>(
    candidates: &'a [HubModelSummary],
    hardware: Option<&HardwareProfile>,
    rotation_seed: u64,
) -> Vec<&'a HubModelSummary> {
    let mut scored: Vec<(bool, f64, &'a HubModelSummary)> = candidates
        .iter()
        .filter(|s| {
            s.is_verified
                && !is_merge_spam(s)
                && !is_non_chat_id_or_arch(&s.repo_id, s.architecture.as_deref())
        })
        .filter_map(|summary| {
            let (fits_vram, score) =
                score_candidate_for_hardware(summary, hardware, rotation_seed)?;
            Some((fits_vram, score, summary))
        })
        .collect();

    if hardware.is_some_and(|hw| !hw.gpus.is_empty() && hw.primary_free_vram_bytes() > 0)
        && scored.iter().any(|(fits_vram, _, _)| *fits_vram)
    {
        scored.retain(|(fits_vram, _, _)| *fits_vram);
    }

    scored.sort_by(|(_, sa, a), (_, sb, b)| {
        sb.total_cmp(sa)
            .then_with(|| b.downloads.cmp(&a.downloads))
            .then_with(|| a.repo_id.cmp(&b.repo_id))
    });

    select_diverse_recommendations(&scored)
}

fn select_diverse_recommendations<'a>(
    scored: &[(bool, f64, &'a HubModelSummary)],
) -> Vec<&'a HubModelSummary> {
    let mut seen_stems = HashSet::new();
    let mut family_counts: HashMap<ModelFamily, usize> = HashMap::new();
    let mut picked = Vec::with_capacity(MAX_HARDWARE_RECOMMENDATIONS);

    for cap in 1..=MAX_PER_FAMILY_RECOMMENDATIONS {
        for &(_, _, summary) in scored {
            if picked.len() >= MAX_HARDWARE_RECOMMENDATIONS {
                return picked;
            }
            let stem = normalized_model_stem(&summary.display_name);
            let family = infer_model_family(summary);
            let used = family_counts.get(&family).copied().unwrap_or(0);
            if used < cap && seen_stems.insert(stem) {
                *family_counts.entry(family).or_insert(0) += 1;
                picked.push(summary);
            }
        }
    }
    picked
}

pub fn rank_query_results(items: &mut [HubModelSummary], raw_query: &str) {
    let q = raw_query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return;
    }
    items.sort_by_key(|summary| {
        if is_merge_spam(summary) {
            3_u8
        } else if !summary.is_verified {
            2_u8
        } else if matches_official_lab_query(summary, &q) {
            0_u8
        } else {
            1_u8
        }
    });
}

fn matches_official_lab_query(summary: &HubModelSummary, query_lower: &str) -> bool {
    if !is_official_lab_author(&summary.author) {
        return false;
    }
    if summary.author.to_ascii_lowercase().contains(query_lower) {
        return true;
    }
    let family = infer_family_brand(summary);
    match family {
        ModelBrand::Qwen => query_lower.contains("qwen") || query_lower.contains("qwq"),
        ModelBrand::Google => query_lower.contains("gemma") || query_lower.contains("google"),
        ModelBrand::Meta => query_lower.contains("llama") || query_lower.contains("meta"),
        ModelBrand::DeepSeek => query_lower.contains("deepseek"),
        ModelBrand::Mistral => {
            query_lower.contains("mistral")
                || query_lower.contains("codestral")
                || query_lower.contains("devstral")
        }
        ModelBrand::Microsoft => query_lower.contains("phi") || query_lower.contains("microsoft"),
        ModelBrand::Nvidia => query_lower.contains("nemotron") || query_lower.contains("nvidia"),
        ModelBrand::Cohere => query_lower.contains("command") || query_lower.contains("aya"),
        _ => false,
    }
}

fn score_candidate_for_hardware(
    summary: &HubModelSummary,
    hardware: Option<&HardwareProfile>,
    rotation_seed: u64,
) -> Option<(bool, f64)> {
    let params_b = parse_parameter_billions(summary);
    let estimated_q4 = estimate_summary_q4_bytes(summary);

    let (fits_vram, mut score) = if let Some(hw) = hardware {
        let approx_bytes = estimated_q4.unwrap_or(6_500_000_000);
        let verdict = FitVerdict::evaluate(hw, approx_bytes, None);
        if !verdict.fits_on_device() {
            return None;
        }
        let tier_score = score_parameter_sweet_spot(params_b, hw)?;
        let confirmed_vram = estimated_q4.is_some() && verdict == FitVerdict::FitsInVram;
        let fit_bonus = match verdict {
            FitVerdict::FitsInVram if confirmed_vram => 65.0,
            FitVerdict::FitsInVram => 20.0,
            FitVerdict::PartialGpuOffload => -18.0,
            FitVerdict::FitsInSystemRam if hw.gpus.is_empty() => 18.0,
            FitVerdict::FitsInSystemRam => -36.0,
            FitVerdict::LikelyTooLarge => return None,
        };
        (confirmed_vram, tier_score + fit_bonus)
    } else {
        let base = match params_b {
            Some(b) if (3.0..=9.5).contains(&b) => 85.0,
            Some(b) if (1.0..3.0).contains(&b) => 65.0,
            Some(b) if b > 20.0 => 20.0,
            _ => 50.0,
        };
        (false, base)
    };

    // Combine log-scaled adoption metrics with bounded daily rotation so verified VRAM-fitting repos rotate cleanly.
    score += ((summary.downloads as f64) + 1.0).log10() * 5.0;
    score += ((summary.likes as f64) + 1.0).log10() * 4.0;
    score += (summary.capabilities.len() as f64) * 3.0;
    if is_official_lab_author(&summary.author) {
        score += 6.0;
    }
    score += deterministic_rotation_jitter(&summary.repo_id, rotation_seed) * 4.5;
    score -= spam_penalty(summary);
    Some((fits_vram, score))
}

fn score_parameter_sweet_spot(params_b: Option<f64>, hw: &HardwareProfile) -> Option<f64> {
    let vram_gib = (hw
        .primary_free_vram_bytes()
        .max(hw.primary_total_vram_bytes()) as f64)
        / GIB_F64;
    let ram_gib = (hw.available_system_ram_bytes as f64) / GIB_F64;
    let Some(b) = params_b else {
        return Some(32.0);
    };

    if hw.gpus.is_empty() || vram_gib < 6.0 {
        if (0.5..=4.5).contains(&b) {
            Some(115.0)
        } else if (4.5..=8.5).contains(&b) && ram_gib >= 10.0 {
            Some(48.0)
        } else {
            None
        }
    } else if vram_gib < 16.0 {
        if (3.8..=9.5).contains(&b) {
            Some(118.0)
        } else if (1.0..3.8).contains(&b) {
            Some(94.0)
        } else if (9.5..=14.8).contains(&b) {
            Some(76.0)
        } else if (0.5..1.0).contains(&b) {
            Some(62.0)
        } else {
            None
        }
    } else if (20.0..=36.0).contains(&b) {
        Some(124.0)
    } else if (12.0..20.0).contains(&b) {
        Some(102.0)
    } else if (6.5..12.0).contains(&b) {
        Some(74.0)
    } else if b > 36.0 && vram_gib >= 36.0 {
        Some(92.0)
    } else {
        Some(34.0)
    }
}

fn normalized_model_stem(display_name: &str) -> String {
    let mut lower = display_name.trim().to_ascii_lowercase();
    for suffix in ["-gguf", "_gguf", "-instruct", "-it"] {
        if let Some(stripped) = lower.strip_suffix(suffix) {
            lower = stripped.to_owned();
        }
    }
    lower
}

pub fn pick_default_quant(options: &[QuantOption]) -> Option<String> {
    options
        .iter()
        .find(|q| q.quant_label == "Q4_K_M")
        .or_else(|| {
            options
                .iter()
                .find(|q| matches!(q.fit_verdict, FitVerdict::FitsInVram))
        })
        .or_else(|| options.first())
        .map(|q| q.quant_label.clone())
}
