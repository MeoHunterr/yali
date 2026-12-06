use serde::{Deserialize, Deserializer};
use yali_core::{CoreError, HardwareProfile, HubModelDetails, HubModelSummary, ModelCapability};

use crate::brand::{infer_model_brand, is_verified_author};
use crate::quants::{
    RepoScoringMeta, group_quant_options, is_gguf, is_mmproj_filename, sibling_to_quant_file,
};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub(crate) enum RawHfGated {
    Bool(bool),
    Mode(String),
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct RawHfModel {
    pub id: Option<String>,
    #[serde(rename = "modelId")]
    pub model_id: Option<String>,
    pub author: Option<String>,
    pub gated: Option<RawHfGated>,
    #[serde(deserialize_with = "de_null_default")]
    pub downloads: u64,
    #[serde(deserialize_with = "de_null_default")]
    pub likes: u64,
    #[serde(rename = "lastModified")]
    pub last_modified: Option<String>,
    #[serde(rename = "pipeline_tag")]
    pub pipeline_tag: Option<String>,
    #[serde(deserialize_with = "de_null_default")]
    pub tags: Vec<String>,
    pub gguf: Option<RawHfGgufMeta>,
    pub safetensors: Option<RawHfParamMeta>,
    pub config: Option<RawHfConfig>,
    #[serde(deserialize_with = "de_null_default")]
    pub siblings: Vec<RawHfSibling>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct RawHfGgufMeta {
    #[serde(deserialize_with = "de_opt_u64")]
    pub total: Option<u64>,
    pub architecture: Option<String>,
    #[serde(deserialize_with = "de_opt_u32")]
    pub context_length: Option<u32>,
    pub chat_template: Option<serde_json::Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct RawHfParamMeta {
    #[serde(deserialize_with = "de_opt_u64")]
    pub total: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct RawHfConfig {
    pub model_type: Option<String>,
    #[serde(deserialize_with = "de_opt_u32")]
    pub max_position_embeddings: Option<u32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct RawHfSibling {
    pub rfilename: String,
    #[serde(deserialize_with = "de_opt_u64")]
    pub size: Option<u64>,
    pub lfs: Option<RawHfLfs>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct RawHfLfs {
    pub oid: Option<String>,
    pub sha256: Option<String>,
    #[serde(deserialize_with = "de_opt_u64")]
    pub size: Option<u64>,
}

fn de_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn de_opt_u64<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(val.and_then(|v| match v {
        serde_json::Value::Number(n) => n
            .as_u64()
            .or_else(|| n.as_f64().filter(|f| *f >= 0.0).map(|f| f.round() as u64)),
        serde_json::Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }))
}

fn de_opt_u32<'de, D>(deserializer: D) -> Result<Option<u32>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(de_opt_u64(deserializer)?.and_then(|n| u32::try_from(n).ok()))
}

pub fn strip_yaml_frontmatter(raw: &str) -> String {
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let after_open = if let Some(rest) = text.strip_prefix("---\n") {
        rest
    } else if let Some(rest) = text.strip_prefix("---\r\n") {
        rest
    } else {
        return text.trim().to_owned();
    };

    let mut offset = 0_usize;
    for chunk in after_open.split_inclusive('\n') {
        offset += chunk.len();
        let trimmed = chunk.trim_end_matches(['\r', '\n', ' ', '\t']);
        if trimmed == "---" || trimmed == "..." {
            return after_open[offset..]
                .trim_start_matches(['\r', '\n'])
                .trim_end()
                .to_owned();
        }
    }
    text.trim().to_owned()
}

impl RawHfModel {
    pub(crate) fn repo_id(&self) -> &str {
        self.id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.model_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_default()
    }
}

pub(crate) fn parse_summary_with_fit_hint(
    raw: &RawHfModel,
) -> Result<(HubModelSummary, Option<u64>), CoreError> {
    let repo_id = raw.repo_id();
    let (parsed_author, parsed_name) = repo_id
        .split_once('/')
        .ok_or_else(|| CoreError::Validation(format!("invalid Hugging Face repo id: {repo_id}")))?;
    let author = raw
        .author
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .unwrap_or(parsed_author)
        .to_owned();
    let architecture = raw
        .gguf
        .as_ref()
        .and_then(|g| g.architecture.clone())
        .or_else(|| raw.config.as_ref().and_then(|c| c.model_type.clone()))
        .filter(|a| !a.trim().is_empty());
    let param_count = extract_param_count(raw);
    let parameter_label =
        extract_param_label_from_text(repo_id).or_else(|| param_count.map(format_parameter_count));
    let capabilities = infer_capabilities(raw, architecture.as_deref());
    let is_verified = is_verified_author(&author);
    let brand_kind = infer_model_brand(&author, parsed_name, architecture.as_deref());

    let summary = HubModelSummary {
        repo_id: repo_id.to_owned(),
        author,
        display_name: parsed_name.to_owned(),
        downloads: raw.downloads,
        likes: raw.likes,
        updated_at: raw.last_modified.clone(),
        parameter_label,
        architecture,
        capabilities,
        is_verified,
        brand_kind,
    };
    summary.validate()?;
    let min_bytes_hint = estimate_min_model_bytes(raw, param_count);
    Ok((summary, min_bytes_hint))
}

pub(crate) fn parse_model_details(
    raw: RawHfModel,
    raw_readme: Option<&str>,
    hardware: Option<&HardwareProfile>,
) -> Result<HubModelDetails, CoreError> {
    let (summary, _) = parse_summary_with_fit_hint(&raw)?;
    let context_length = raw
        .gguf
        .as_ref()
        .and_then(|g| g.context_length)
        .or_else(|| raw.config.as_ref().and_then(|c| c.max_position_embeddings))
        .filter(|&c| c > 0);
    let quant_options = group_quant_options(
        &raw.siblings,
        RepoScoringMeta {
            is_vision: summary.capabilities.contains(&ModelCapability::Vision),
            architecture: summary.architecture.as_deref(),
            parameter_count: extract_param_count(&raw),
            context_length,
            hardware,
        },
    );
    let readme_markdown = raw_readme.map_or_else(String::new, strip_yaml_frontmatter);
    let details = HubModelDetails {
        summary,
        context_length,
        quant_options,
        readme_markdown,
    };
    details.validate()?;
    Ok(details)
}

fn extract_param_count(raw: &RawHfModel) -> Option<u64> {
    raw.gguf
        .as_ref()
        .and_then(|g| g.total)
        .or_else(|| raw.safetensors.as_ref().and_then(|s| s.total))
        .filter(|&n| n > 0)
}

const VISION_TAGS: &[&str] = &["vision", "multimodal", "image-text-to-text", "vlm", "llava"];
const VISION_ID_HINTS: &[&str] = &[
    "-vl-",
    "-vl",
    "llava",
    "pixtral",
    "minicpm-v",
    "internvl",
    "moondream",
];
const TOOL_TAGS: &[&str] = &[
    "tool-use",
    "tool_use",
    "function-calling",
    "function_calling",
    "tools",
    "agent",
];
const TOOL_ID_HINTS: &[&str] = &["hermes", "functionary", "toolace", "watt-tool", "hammer"];
const REASONING_TAGS: &[&str] = &["reasoning", "thinking", "chain-of-thought", "cot"];
const REASONING_ID_HINTS: &[&str] = &[
    "deepseek-r1",
    "-r1-",
    "-r1",
    "qwq",
    "thinking",
    "reason",
    "openthinker",
    "sky-t1",
];
const CODING_TAGS: &[&str] = &["code", "coding", "code-generation"];
const CODING_ID_HINTS: &[&str] = &[
    "coder",
    "codestral",
    "starcoder",
    "codellama",
    "codegemma",
    "devstral",
];

fn infer_capabilities(raw: &RawHfModel, architecture: Option<&str>) -> Vec<ModelCapability> {
    let id_lower = raw.repo_id().to_ascii_lowercase();
    let arch_lower = architecture.unwrap_or_default().to_ascii_lowercase();
    let pipe = raw.pipeline_tag.as_deref().unwrap_or_default();
    let has_mmproj = raw
        .siblings
        .iter()
        .any(|s| is_gguf(&s.rfilename) && is_mmproj_filename(&s.rfilename));
    let chat_tmpl = raw
        .gguf
        .as_ref()
        .and_then(|g| g.chat_template.as_ref())
        .map(serde_json::Value::to_string)
        .unwrap_or_default();
    let has_tag = |candidates: &[&str]| {
        raw.tags
            .iter()
            .any(|t| candidates.iter().any(|c| t.eq_ignore_ascii_case(c)))
    };

    let mut caps = Vec::with_capacity(4);
    if has_mmproj
        || matches!(
            pipe,
            "image-text-to-text" | "visual-question-answering" | "any-to-any"
        )
        || has_tag(VISION_TAGS)
        || contains_any(&id_lower, VISION_ID_HINTS)
        || contains_any(&arch_lower, &["vl", "llava", "clip", "mllama"])
    {
        caps.push(ModelCapability::Vision);
    }
    if has_tag(TOOL_TAGS)
        || contains_any(&chat_tmpl, &["tool_calls", "<tools>", "[AVAILABLE_TOOLS]"])
        || contains_any(&id_lower, TOOL_ID_HINTS)
    {
        caps.push(ModelCapability::ToolUse);
    }
    if has_tag(REASONING_TAGS) || contains_any(&id_lower, REASONING_ID_HINTS) {
        caps.push(ModelCapability::Reasoning);
    }
    if has_tag(CODING_TAGS) || contains_any(&id_lower, CODING_ID_HINTS) {
        caps.push(ModelCapability::Coding);
    }
    caps
}

fn estimate_min_model_bytes(raw: &RawHfModel, param_count: Option<u64>) -> Option<u64> {
    let min_sibling = raw
        .siblings
        .iter()
        .filter_map(sibling_to_quant_file)
        .filter(|f| !is_mmproj_filename(&f.filename))
        .map(|f| f.size_bytes)
        .min();
    min_sibling.or_else(|| param_count.map(|p| (p / 2).max(1)))
}

fn extract_param_label_from_text(repo_id: &str) -> Option<String> {
    for token in repo_id.split(['/', '-', '_']) {
        let upper = token.to_ascii_uppercase();
        if let Some(num) = upper.strip_suffix('B').or_else(|| upper.strip_suffix('M')) {
            let unit = &upper[upper.len() - 1..];
            let valid = if let Some((experts, size)) = num.split_once('X') {
                is_decimal_number(experts) && is_decimal_number(size)
            } else {
                is_decimal_number(num)
            };
            if valid {
                return Some(format!("{}{unit}", num.replace('X', "x")));
            }
        }
    }
    None
}

fn is_decimal_number(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().any(|b| b.is_ascii_digit())
        && s.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && s.bytes().filter(|&b| b == b'.').count() <= 1
}

fn format_parameter_count(params: u64) -> String {
    if params >= 1_000_000_000 {
        let billions_x10 = (params + 50_000_000) / 100_000_000;
        if billions_x10.is_multiple_of(10) {
            format!("{}B", billions_x10 / 10)
        } else {
            format!("{}.{}B", billions_x10 / 10, billions_x10 % 10)
        }
    } else {
        format!("{}M", (params / 1_000_000).max(1))
    }
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}
