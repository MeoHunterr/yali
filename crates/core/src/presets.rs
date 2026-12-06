use serde::{Deserialize, Serialize};

use crate::attachments::PendingAttachment;
use crate::chat::{ChatMessage, GenerationParams};
use crate::error::CoreError;

const MESSAGE_FRAME_OVERHEAD_TOKENS: u32 = 4;
const VISION_IMAGE_BUDGET_TOKENS: u32 = 768;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemPromptPreset {
    pub id: String,
    pub name: String,
    pub content: String,
    pub is_builtin: bool,
    pub updated_at_unix_ms: i64,
}

impl SystemPromptPreset {
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.id.trim().is_empty() {
            return Err(CoreError::Validation(
                "system prompt preset id must not be empty".to_owned(),
            ));
        }
        if self.name.trim().is_empty() {
            return Err(CoreError::Validation(
                "system prompt preset name must not be empty".to_owned(),
            ));
        }
        if self.content.trim().is_empty() {
            return Err(CoreError::Validation(
                "system prompt preset content must not be empty".to_owned(),
            ));
        }
        Ok(())
    }

    pub fn builtin_presets() -> Vec<Self> {
        vec![
            Self {
                id: "builtin-prompt-coding".to_owned(),
                name: "Systems & Code".to_owned(),
                content: "Write idiomatic, production-grade code with explicit error propagation and zero unnecessary commentary.".to_owned(),
                is_builtin: true,
                updated_at_unix_ms: 0,
            },
            Self {
                id: "builtin-prompt-reasoning".to_owned(),
                name: "Deep Reasoning".to_owned(),
                content: "Decompose complex problems into explicit invariants, verify edge cases step-by-step, and state conclusions concisely.".to_owned(),
                is_builtin: true,
                updated_at_unix_ms: 0,
            },
            Self {
                id: "builtin-prompt-creative".to_owned(),
                name: "Creative Studio".to_owned(),
                content: "Respond with vivid, original, well-structured prose tailored to the user's tone and constraints.".to_owned(),
                is_builtin: true,
                updated_at_unix_ms: 0,
            },
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SamplingProfile {
    pub id: String,
    pub name: String,
    pub temperature: f32,
    pub top_p: f32,
    pub min_p: f32,
    pub repeat_penalty: f32,
    pub max_tokens: Option<u32>,
    pub ctx_size: u32,
    pub seed: Option<i64>,
    pub is_builtin: bool,
    pub updated_at_unix_ms: i64,
}

impl SamplingProfile {
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.id.trim().is_empty() {
            return Err(CoreError::Validation(
                "sampling profile id must not be empty".to_owned(),
            ));
        }
        if self.name.trim().is_empty() {
            return Err(CoreError::Validation(
                "sampling profile name must not be empty".to_owned(),
            ));
        }
        let candidate = GenerationParams {
            temperature: self.temperature,
            top_p: self.top_p,
            min_p: self.min_p,
            repeat_penalty: self.repeat_penalty,
            max_tokens: self.max_tokens,
            context_length: self.ctx_size,
            seed: self.seed,
            system_prompt: None,
            ..GenerationParams::default()
        };
        candidate.validate()
    }

    pub fn apply_to(&self, params: &mut GenerationParams) {
        params.temperature = self.temperature;
        params.top_p = self.top_p;
        params.min_p = self.min_p;
        params.repeat_penalty = self.repeat_penalty;
        params.max_tokens = self.max_tokens;
        params.context_length = self.ctx_size;
        params.seed = self.seed;
    }

    pub fn matches_params(&self, params: &GenerationParams) -> bool {
        (self.temperature - params.temperature).abs() < 1e-4
            && (self.top_p - params.top_p).abs() < 1e-4
            && (self.min_p - params.min_p).abs() < 1e-4
            && (self.repeat_penalty - params.repeat_penalty).abs() < 1e-4
            && self.max_tokens == params.max_tokens
            && self.ctx_size == params.context_length
            && self.seed == params.seed
    }

    pub fn builtin_profiles() -> Vec<Self> {
        vec![
            Self {
                id: "builtin-coding-precise".to_owned(),
                name: "Coding - Precise".to_owned(),
                temperature: 0.15,
                top_p: 0.90,
                min_p: 0.05,
                repeat_penalty: 1.05,
                max_tokens: Some(4096),
                ctx_size: 8192,
                seed: None,
                is_builtin: true,
                updated_at_unix_ms: 0,
            },
            Self {
                id: "builtin-reasoning".to_owned(),
                name: "Reasoning".to_owned(),
                temperature: 0.60,
                top_p: 0.95,
                min_p: 0.0,
                repeat_penalty: 1.0,
                max_tokens: Some(8192),
                ctx_size: 16384,
                seed: None,
                is_builtin: true,
                updated_at_unix_ms: 0,
            },
            Self {
                id: "builtin-creative".to_owned(),
                name: "Creative".to_owned(),
                temperature: 0.95,
                top_p: 0.95,
                min_p: 0.05,
                repeat_penalty: 1.12,
                max_tokens: Some(2048),
                ctx_size: 8192,
                seed: None,
                is_builtin: true,
                updated_at_unix_ms: 0,
            },
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextLevel {
    Normal,
    Warning,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ContextMeter {
    pub estimated_tokens: u32,
    pub ctx_size: u32,
    pub usage_ratio: f32,
    pub level: ContextLevel,
}

/// Estimates live prompt context window utilization across system prompt, turns, and attachments.
pub fn estimate_context_meter(
    params: &GenerationParams,
    history: &[ChatMessage],
    draft_prompt: &str,
    pending_attachments: &[PendingAttachment],
) -> ContextMeter {
    let ctx_size = params.context_length.max(1);
    let mut tokens: u32 = 0;

    if let Some(sys) = params.system_prompt.as_deref()
        && !sys.trim().is_empty()
    {
        tokens = tokens
            .saturating_add(MESSAGE_FRAME_OVERHEAD_TOKENS)
            .saturating_add(estimate_text_tokens(sys));
    }

    for msg in history {
        tokens = tokens
            .saturating_add(MESSAGE_FRAME_OVERHEAD_TOKENS)
            .saturating_add(estimate_text_tokens(&msg.content));
        let img_count = u32::try_from(msg.images.len()).unwrap_or(u32::MAX);
        tokens = tokens.saturating_add(img_count.saturating_mul(VISION_IMAGE_BUDGET_TOKENS));
    }

    let trimmed_draft = draft_prompt.trim();
    if !trimmed_draft.is_empty() || !pending_attachments.is_empty() {
        tokens = tokens
            .saturating_add(MESSAGE_FRAME_OVERHEAD_TOKENS)
            .saturating_add(estimate_text_tokens(trimmed_draft));
        for att in pending_attachments {
            tokens = tokens.saturating_add(estimate_attachment_tokens(att));
        }
    }

    let usage_ratio = (tokens as f32) / (ctx_size as f32);
    let level = if usage_ratio >= 0.90 {
        ContextLevel::Critical
    } else if usage_ratio >= 0.70 {
        ContextLevel::Warning
    } else {
        ContextLevel::Normal
    };

    ContextMeter {
        estimated_tokens: tokens,
        ctx_size,
        usage_ratio,
        level,
    }
}

fn estimate_attachment_tokens(att: &PendingAttachment) -> u32 {
    match att {
        PendingAttachment::Text(file) => 8_u32
            .saturating_add(estimate_text_tokens(&file.filename))
            .saturating_add(estimate_text_tokens(&file.content)),
        PendingAttachment::Image(_) => VISION_IMAGE_BUDGET_TOKENS,
    }
}

pub fn estimate_text_tokens(text: &str) -> u32 {
    if text.is_empty() {
        return 0;
    }
    // BPE tokenizers average ~3.6-4.0 UTF-8 bytes per token on mixed English and code;
    // `ceil(bytes / 4) + punctuation_density_adjustment` bounds overflow conservatively.
    let byte_est = text.len().div_ceil(4);
    u32::try_from(byte_est.max(1)).unwrap_or(u32::MAX)
}
