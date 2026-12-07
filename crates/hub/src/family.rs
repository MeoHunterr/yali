use std::time::{SystemTime, UNIX_EPOCH};

use yali_core::HubModelSummary;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ModelFamily {
    Llama,
    Gemma,
    DeepSeek,
    Mistral,
    Phi,
    Qwen,
    CommandR,
    Yi,
    SmolLM,
    InternLM,
    Other,
}

impl ModelFamily {
    pub const FILTER_CHIPS: [Self; 6] = [
        Self::Llama,
        Self::Gemma,
        Self::DeepSeek,
        Self::Mistral,
        Self::Phi,
        Self::Qwen,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Llama => "Llama",
            Self::Gemma => "Gemma",
            Self::DeepSeek => "DeepSeek",
            Self::Mistral => "Mistral",
            Self::Phi => "Phi",
            Self::Qwen => "Qwen",
            Self::CommandR => "Command-R",
            Self::Yi => "Yi",
            Self::SmolLM => "SmolLM",
            Self::InternLM => "InternLM",
            Self::Other => "Other",
        }
    }
}

const HYPE_SPAM_PHRASES: &[&str] = &[
    "cold-fusion",
    "coldfusion",
    "super-merge",
    "frankenmerge",
    "no-refusal",
    "dark-champion",
    "rp-max",
    "expert-merge",
    "godmode",
    "brainrot",
];

const HYPE_SPAM_TOKENS: &[&str] = &[
    "turbo",
    "heretic",
    "uncensored",
    "abliterated",
    "agi",
    "200x",
    "100x",
    "10x",
    "nsfw",
    "jailbreak",
    "unfiltered",
    "dealigned",
    "erotica",
    "hyper",
    "omega",
    "ultimate",
    "chaos",
    "anarchy",
    "evil",
    "infinity",
    "uncensor",
];

pub fn infer_model_family(summary: &HubModelSummary) -> ModelFamily {
    infer_family_from_parts(
        &summary.author,
        &summary.display_name,
        summary.architecture.as_deref(),
    )
}

pub fn infer_family_from_parts(
    author: &str,
    display_name: &str,
    architecture: Option<&str>,
) -> ModelFamily {
    let name = display_name.to_ascii_lowercase();
    let arch = architecture.unwrap_or_default().to_ascii_lowercase();
    if let Some(fam) = match_name_or_arch_family(&name, &arch) {
        return fam;
    }
    match author.trim().to_ascii_lowercase().as_str() {
        "qwen" => ModelFamily::Qwen,
        "google" => ModelFamily::Gemma,
        "meta-llama" => ModelFamily::Llama,
        "deepseek-ai" => ModelFamily::DeepSeek,
        "mistralai" => ModelFamily::Mistral,
        "microsoft" => ModelFamily::Phi,
        "cohereforai" => ModelFamily::CommandR,
        "01-ai" => ModelFamily::Yi,
        "huggingfacetb" => ModelFamily::SmolLM,
        "internlm" | "opengvlab" => ModelFamily::InternLM,
        _ => ModelFamily::Other,
    }
}

fn match_name_or_arch_family(name: &str, arch: &str) -> Option<ModelFamily> {
    if name.contains("deepseek") || arch.contains("deepseek") {
        Some(ModelFamily::DeepSeek)
    } else if name.contains("smollm") || name.contains("smolvlm") || arch.contains("smollm") {
        Some(ModelFamily::SmolLM)
    } else if name.contains("internlm") || name.contains("internvl") || arch.contains("intern") {
        Some(ModelFamily::InternLM)
    } else if name.contains("qwen") || name.contains("qwq") || arch.contains("qwen") {
        Some(ModelFamily::Qwen)
    } else if name.contains("gemma") || arch.contains("gemma") {
        Some(ModelFamily::Gemma)
    } else if name.contains("mistral")
        || name.contains("mixtral")
        || name.contains("codestral")
        || name.contains("devstral")
        || name.contains("pixtral")
        || name.contains("ministral")
        || arch.contains("mistral")
    {
        Some(ModelFamily::Mistral)
    } else if is_phi_name(name) || arch.starts_with("phi") {
        Some(ModelFamily::Phi)
    } else if name.contains("command-r")
        || name.contains("command_r")
        || name.contains("c4ai-command")
        || name.contains("aya-")
        || arch.contains("command-r")
        || arch.contains("cohere")
    {
        Some(ModelFamily::CommandR)
    } else if is_yi_name(name) {
        Some(ModelFamily::Yi)
    } else if name.contains("llama")
        || name.contains("llava")
        || name.contains("hermes")
        || arch == "llama"
        || arch == "mllama"
    {
        Some(ModelFamily::Llama)
    } else {
        None
    }
}

fn is_phi_name(lower: &str) -> bool {
    lower.starts_with("phi-")
        || lower.starts_with("phi_")
        || lower.starts_with("phi3")
        || lower.starts_with("phi4")
        || lower.contains("-phi-")
        || lower.contains("_phi_")
        || lower.contains("-phi3")
        || lower.contains("-phi4")
}

fn is_yi_name(lower: &str) -> bool {
    lower.starts_with("yi-")
        || lower.starts_with("yi_")
        || lower.contains("-yi-")
        || lower.contains("_yi_")
        || lower.contains("yi-coder")
        || lower.contains("yi-1.5")
}

pub fn count_hype_tokens(repo_name: &str) -> usize {
    let lower = repo_name.to_ascii_lowercase();
    let mut hits = HYPE_SPAM_PHRASES
        .iter()
        .filter(|phrase| lower.contains(**phrase))
        .count();
    for tok in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        if !tok.is_empty() && HYPE_SPAM_TOKENS.contains(&tok) {
            hits += 1;
        }
    }
    hits
}

pub fn is_merge_spam(summary: &HubModelSummary) -> bool {
    count_hype_tokens(&summary.display_name) >= 3
}

pub fn spam_penalty(summary: &HubModelSummary) -> f64 {
    let hits = count_hype_tokens(&summary.display_name);
    if hits >= 3 {
        60.0 + ((hits - 3) as f64) * 15.0
    } else if hits > 0 && !summary.is_verified {
        (hits as f64) * 12.0
    } else if hits > 0 {
        (hits as f64) * 10.0
    } else {
        0.0
    }
}

pub fn canonical_browse_stem(display_name: &str) -> String {
    let mut lower = display_name.trim().to_ascii_lowercase();
    loop {
        let before_len = lower.len();
        for suffix in [
            "-gguf", "_gguf", ".gguf", "-imatrix", "_imatrix", "-imat", "_imat", "-fp16", "-bf16",
            "-q4_k_m", "-q8_0",
        ] {
            if let Some(stripped) = lower.strip_suffix(suffix) {
                lower = stripped.to_owned();
            }
        }
        if lower.len() == before_len {
            break;
        }
    }
    lower
}

pub fn utc_day_number() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |dur| dur.as_secs() / 86_400)
}

pub fn effective_rotation_seed(refresh_seed: u32) -> u64 {
    splitmix64(utc_day_number().wrapping_add(u64::from(refresh_seed).wrapping_mul(0x9E37_79B9)))
}

pub fn deterministic_rotation_jitter(repo_id: &str, seed: u64) -> f64 {
    let mut hash: u64 = 0xCBF2_9CE4_8422_2325 ^ seed;
    for byte in repo_id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01B3);
    }
    let mixed = splitmix64(hash);
    ((mixed >> 11) as f64) / ((1_u64 << 53) as f64)
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}
