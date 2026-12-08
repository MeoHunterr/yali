use yali_core::ModelCapability;

use crate::parser::RawHfModel;
use crate::quants::{is_gguf, is_mmproj_filename};

const NON_CHAT_PIPELINES: &[&str] = &[
    "automatic-speech-recognition",
    "audio-to-audio",
    "audio-classification",
    "text-to-speech",
    "text-to-audio",
    "voice-activity-detection",
    "feature-extraction",
    "sentence-similarity",
    "text-ranking",
    "text-classification",
    "text-to-image",
    "image-to-image",
    "text-to-video",
    "image-to-video",
];

const NON_CHAT_TAGS: &[&str] = &[
    "automatic-speech-recognition",
    "asr",
    "speech-recognition",
    "whisper",
    "tts",
    "text-to-speech",
    "audio-generation",
    "feature-extraction",
    "sentence-similarity",
    "sentence-transformers",
    "text-embeddings-inference",
    "embeddings",
    "embedding",
    "text-ranking",
    "reranker",
    "reranking",
    "cross-encoder",
];

const NON_CHAT_ID_HINTS: &[&str] = &[
    "-asr-",
    "_asr_",
    "-asr",
    "_asr",
    "whisper",
    "parakeet",
    "sensevoice",
    "-tts-",
    "_tts_",
    "-tts",
    "audio.cpp",
    "embedding",
    "-embed-",
    "_embed_",
    "-embed",
    "nomic-embed",
    "bge-",
    "mxbai-embed",
    "snowflake-arctic-embed",
    "reranker",
    "rerank",
];

const NON_CHAT_ARCH_HINTS: &[&str] = &["whisper", "qwen3a", "wav2vec", "bert", "roberta"];

const VISION_TAGS: &[&str] = &["vision", "multimodal", "image-text-to-text", "vlm", "llava"];
const VISION_ID_HINTS: &[&str] = &[
    "-vl-",
    "-vl",
    "llava",
    "pixtral",
    "minicpm-v",
    "internvl",
    "moondream",
    "smolvlm",
    "paligemma",
    "idefics",
    "molmo",
    "gemma-3-4b",
    "gemma-3-12b",
    "gemma-3-27b",
    "gemma3-4b",
    "gemma3-12b",
    "gemma3-27b",
    "llama-3.2-11b-vision",
    "llama-3.2-90b-vision",
];
const TEXT_ONLY_GEMMA3_HINTS: &[&str] = &["gemma-3-1b", "gemma-3-270m", "gemma3-1b", "gemma3-270m"];
const TOOL_TAGS: &[&str] = &[
    "tool-use",
    "tool_use",
    "function-calling",
    "function_calling",
    "tools",
    "agent",
    "agentic",
];
const TOOL_ID_HINTS: &[&str] = &[
    "hermes",
    "functionary",
    "toolace",
    "watt-tool",
    "hammer",
    "command-r",
    "command_r",
    "xlam",
    "gorilla",
    "mistral-nemo",
    "mistral-small",
    "devstral",
    "llama-3.1",
    "llama-3.3",
    "qwen2.5",
    "qwen3",
    "granite-3",
];
const REASONING_TAGS: &[&str] = &["reasoning", "thinking", "chain-of-thought", "cot"];
const REASONING_ID_HINTS: &[&str] = &[
    "deepseek-r1",
    "-r1-",
    "-r1",
    "r1-distill",
    "qwq",
    "qwen3",
    "thinking",
    "reason",
    "openthinker",
    "sky-t1",
    "nemotron",
    "deephermes",
    "cogito",
];
const CODING_TAGS: &[&str] = &["code", "coding", "code-generation", "programming"];
const CODING_ID_HINTS: &[&str] = &[
    "coder",
    "codestral",
    "starcoder",
    "codellama",
    "codegemma",
    "devstral",
    "yi-coder",
    "opencoder",
    "granite-code",
    "deepcoder",
];

pub(crate) fn is_non_chat_model(raw: &RawHfModel, architecture: Option<&str>) -> bool {
    let pipe = raw.pipeline_tag.as_deref().unwrap_or_default();
    if NON_CHAT_PIPELINES
        .iter()
        .any(|p| pipe.eq_ignore_ascii_case(p))
    {
        return true;
    }
    if raw
        .tags
        .iter()
        .any(|t| NON_CHAT_TAGS.iter().any(|c| t.eq_ignore_ascii_case(c)))
    {
        return true;
    }
    is_non_chat_id_or_arch(raw.repo_id(), architecture)
}

pub(crate) fn is_non_chat_id_or_arch(repo_id: &str, architecture: Option<&str>) -> bool {
    let id_lower = repo_id.to_ascii_lowercase();
    if contains_any(&id_lower, NON_CHAT_ID_HINTS) {
        return true;
    }
    let arch_lower = architecture.unwrap_or_default().to_ascii_lowercase();
    !arch_lower.is_empty() && contains_any(&arch_lower, NON_CHAT_ARCH_HINTS)
}

pub(crate) fn infer_capabilities(
    raw: &RawHfModel,
    architecture: Option<&str>,
) -> Vec<ModelCapability> {
    if is_non_chat_model(raw, architecture) {
        return Vec::new();
    }

    let id_lower = raw.repo_id().to_ascii_lowercase();
    let arch_lower = architecture.unwrap_or_default().to_ascii_lowercase();
    let is_text_only_gemma3 = contains_any(&id_lower, TEXT_ONLY_GEMMA3_HINTS);
    let mut caps = Vec::with_capacity(4);
    if !is_text_only_gemma3 && has_vision_capability(raw, &id_lower, &arch_lower) {
        caps.push(ModelCapability::Vision);
    }
    if has_tool_capability(raw, &id_lower) {
        caps.push(ModelCapability::ToolUse);
    }
    if !is_text_only_gemma3
        && (has_any_tag(&raw.tags, REASONING_TAGS) || contains_any(&id_lower, REASONING_ID_HINTS))
    {
        caps.push(ModelCapability::Reasoning);
    }
    if has_any_tag(&raw.tags, CODING_TAGS) || contains_any(&id_lower, CODING_ID_HINTS) {
        caps.push(ModelCapability::Coding);
    }
    caps
}

fn has_vision_capability(raw: &RawHfModel, id_lower: &str, arch_lower: &str) -> bool {
    let pipe = raw.pipeline_tag.as_deref().unwrap_or_default();
    let has_mmproj = raw
        .siblings
        .iter()
        .any(|s| is_gguf(&s.rfilename) && is_mmproj_filename(&s.rfilename));
    has_mmproj
        || matches!(
            pipe,
            "image-text-to-text" | "visual-question-answering" | "any-to-any"
        )
        || has_any_tag(&raw.tags, VISION_TAGS)
        || contains_any(id_lower, VISION_ID_HINTS)
        || contains_any(arch_lower, &["vl", "llava", "clip", "mllama", "pixtral"])
}

fn has_tool_capability(raw: &RawHfModel, id_lower: &str) -> bool {
    let chat_tmpl = raw
        .gguf
        .as_ref()
        .and_then(|g| g.chat_template.as_ref())
        .map(serde_json::Value::to_string)
        .unwrap_or_default();
    has_any_tag(&raw.tags, TOOL_TAGS)
        || contains_any(
            &chat_tmpl,
            &[
                "tool_calls",
                "<tools>",
                "[AVAILABLE_TOOLS]",
                "<tool_call>",
                "builtin_tools",
            ],
        )
        || contains_any(id_lower, TOOL_ID_HINTS)
}

fn has_any_tag(tags: &[String], candidates: &[&str]) -> bool {
    tags.iter()
        .any(|t| candidates.iter().any(|c| t.eq_ignore_ascii_case(c)))
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}
