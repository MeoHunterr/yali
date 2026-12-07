use yali_core::{HubModelSummary, ModelBrand};

pub const VERIFIED_AUTHORS: &[&str] = &[
    "Qwen",
    "google",
    "meta-llama",
    "deepseek-ai",
    "mistralai",
    "microsoft",
    "NousResearch",
    "HuggingFaceTB",
    "01-ai",
    "ggml-org",
    "unsloth",
    "bartowski",
    "lmstudio-community",
    "nvidia",
    "CohereForAI",
];

const OFFICIAL_LAB_AUTHORS: &[&str] = &[
    "qwen",
    "google",
    "meta-llama",
    "deepseek-ai",
    "mistralai",
    "microsoft",
    "nousresearch",
    "huggingfacetb",
    "01-ai",
    "nvidia",
    "cohereforai",
];

pub fn is_verified_author(author: &str) -> bool {
    let trimmed = author.trim();
    VERIFIED_AUTHORS
        .iter()
        .any(|trusted| trimmed.eq_ignore_ascii_case(trusted))
}

pub fn is_official_lab_author(author: &str) -> bool {
    let trimmed = author.trim();
    OFFICIAL_LAB_AUTHORS
        .iter()
        .any(|lab| trimmed.eq_ignore_ascii_case(lab))
}

pub fn infer_model_brand(author: &str, repo_name: &str, architecture: Option<&str>) -> ModelBrand {
    let author_lower = author.trim().to_ascii_lowercase();
    match author_lower.as_str() {
        "qwen" => return ModelBrand::Qwen,
        "google" => return ModelBrand::Google,
        "meta-llama" => return ModelBrand::Meta,
        "deepseek-ai" => return ModelBrand::DeepSeek,
        "mistralai" => return ModelBrand::Mistral,
        "microsoft" => return ModelBrand::Microsoft,
        "unsloth" => return ModelBrand::Unsloth,
        "ggml-org" | "ggerganov" => return ModelBrand::Ggml,
        "bartowski" => return ModelBrand::Bartowski,
        "nvidia" => return ModelBrand::Nvidia,
        "cohereforai" => return ModelBrand::Cohere,
        _ => {}
    }
    infer_brand_from_text(repo_name, architecture)
}

pub(crate) fn infer_family_brand(summary: &HubModelSummary) -> ModelBrand {
    let from_text = infer_brand_from_text(&summary.display_name, summary.architecture.as_deref());
    if from_text != ModelBrand::Community {
        from_text
    } else {
        summary.brand_kind
    }
}

fn infer_brand_from_text(repo_name: &str, architecture: Option<&str>) -> ModelBrand {
    let lower = repo_name.to_ascii_lowercase();
    let arch = architecture.unwrap_or_default().to_ascii_lowercase();

    if lower.contains("qwen") || lower.contains("qwq") || arch.contains("qwen") {
        ModelBrand::Qwen
    } else if lower.contains("gemma") || lower.contains("google") || arch.contains("gemma") {
        ModelBrand::Google
    } else if lower.contains("deepseek") || arch.contains("deepseek") {
        ModelBrand::DeepSeek
    } else if lower.contains("mistral")
        || lower.contains("mixtral")
        || lower.contains("codestral")
        || lower.contains("pixtral")
        || lower.contains("devstral")
        || lower.contains("ministral")
        || arch.contains("mistral")
    {
        ModelBrand::Mistral
    } else if lower.contains("phi-")
        || lower.starts_with("phi")
        || lower.contains("microsoft")
        || arch.starts_with("phi")
    {
        ModelBrand::Microsoft
    } else if lower.contains("nemotron") || lower.contains("nvidia") {
        ModelBrand::Nvidia
    } else if lower.contains("command-r") || lower.contains("aya-") || lower.contains("cohere") {
        ModelBrand::Cohere
    } else if lower.contains("llama") || lower.contains("meta") || arch == "llama" {
        ModelBrand::Meta
    } else if lower.contains("unsloth") {
        ModelBrand::Unsloth
    } else if lower.contains("ggml") {
        ModelBrand::Ggml
    } else if lower.contains("bartowski") {
        ModelBrand::Bartowski
    } else {
        ModelBrand::Community
    }
}
