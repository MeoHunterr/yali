use std::fmt;

use serde::{Deserialize, Serialize};
use yali_core::{
    DEFAULT_API_SERVER_PORT, GenerationParams, HardwareProfile, KvCacheQuant, MAX_CONTEXT_LENGTH,
    ModelDescriptor,
};

use crate::message_types::default_models_dir;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatFontScale {
    Compact,
    #[default]
    Default,
    Comfortable,
    Large,
}

impl ChatFontScale {
    pub const ALL: [Self; 4] = [Self::Compact, Self::Default, Self::Comfortable, Self::Large];

    pub const fn px(self) -> f32 {
        match self {
            Self::Compact => 13.0,
            Self::Default => 14.0,
            Self::Comfortable => 15.5,
            Self::Large => 17.0,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact (13px)",
            Self::Default => "Default (14px)",
            Self::Comfortable => "Comfortable (15.5px)",
            Self::Large => "Large (17px)",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageLayoutStyle {
    #[default]
    Bubble,
    Block,
}

impl MessageLayoutStyle {
    pub const ALL: [Self; 2] = [Self::Bubble, Self::Block];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Bubble => "Bubble",
            Self::Block => "Block",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextLengthPolicy {
    #[default]
    Custom,
    ModelMaximum,
}

impl ContextLengthPolicy {
    pub const ALL: [Self; 2] = [Self::Custom, Self::ModelMaximum];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Custom => "Custom default",
            Self::ModelMaximum => "Model maximum (VRAM-clamped)",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageDimensionLimit {
    Px1024,
    Px1536,
    #[default]
    Px2048,
    Original,
}

impl ImageDimensionLimit {
    pub const ALL: [Self; 4] = [Self::Px1024, Self::Px1536, Self::Px2048, Self::Original];

    pub const fn max_px(self) -> Option<u32> {
        match self {
            Self::Px1024 => Some(1024),
            Self::Px1536 => Some(1536),
            Self::Px2048 => Some(2048),
            Self::Original => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Px1024 => "1024 px",
            Self::Px1536 => "1536 px",
            Self::Px2048 => "2048 px",
            Self::Original => "Original",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryGuardrailMode {
    Strict,
    #[default]
    Balanced,
    Relaxed,
}

impl MemoryGuardrailMode {
    pub const ALL: [Self; 3] = [Self::Strict, Self::Balanced, Self::Relaxed];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Strict => "Strict",
            Self::Balanced => "Balanced",
            Self::Relaxed => "Relaxed",
        }
    }

    pub const fn hint(self) -> &'static str {
        match self {
            Self::Strict => "Block loads predicted to exceed total VRAM + RAM",
            Self::Balanced => "Warn when a model spills heavily to system RAM",
            Self::Relaxed => "Allow any load attempt without guardrails",
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StudioSettings {
    pub llama_binary_path: String,
    pub ollama_url: String,
    pub openai_url: String,
    pub openai_api_key: Option<String>,
    pub active_model_id: Option<String>,
    #[serde(default = "default_models_dir")]
    pub default_models_dir: String,
    #[serde(default = "default_api_port")]
    pub api_server_port: u16,
    #[serde(default)]
    pub api_server_cors: bool,
    #[serde(default)]
    pub api_server_key: Option<String>,
    #[serde(default)]
    pub auto_load_last_model: bool,
    #[serde(default = "default_true")]
    pub eject_model_on_exit: bool,
    #[serde(default)]
    pub last_used_model_id: Option<String>,
    #[serde(default = "default_true")]
    pub auto_open_downloads_popover: bool,
    #[serde(default = "default_true")]
    pub always_show_preload_panel: bool,
    #[serde(default = "default_true")]
    pub confirm_before_delete: bool,
    #[serde(default)]
    pub chat_font_scale: ChatFontScale,
    #[serde(default)]
    pub message_layout_style: MessageLayoutStyle,
    #[serde(default)]
    pub expand_chat_full_width: bool,
    #[serde(default = "default_true")]
    pub auto_scroll_while_generating: bool,
    #[serde(default)]
    pub expand_reasoning_by_default: bool,
    #[serde(default = "default_true")]
    pub auto_collapse_reasoning_on_answer: bool,
    #[serde(default = "default_true")]
    pub render_markdown_by_default: bool,
    #[serde(default = "default_true")]
    pub show_message_telemetry: bool,
    #[serde(default)]
    pub context_length_policy: ContextLengthPolicy,
    #[serde(default = "default_context_length")]
    pub default_context_length: u32,
    #[serde(default)]
    pub default_system_prompt: String,
    #[serde(default = "default_temperature")]
    pub default_temperature: f32,
    #[serde(default = "default_top_p")]
    pub default_top_p: f32,
    #[serde(default = "default_min_p")]
    pub default_min_p: f32,
    #[serde(default = "default_true")]
    pub default_thinking_enabled: bool,
    #[serde(default)]
    pub max_image_dimension: ImageDimensionLimit,
    #[serde(default)]
    pub idle_ttl_enabled: bool,
    #[serde(default = "default_idle_ttl_minutes")]
    pub idle_ttl_minutes: u32,
    #[serde(default)]
    pub cpu_threads: Option<u32>,
    #[serde(default = "default_true")]
    pub default_flash_attention: bool,
    #[serde(default)]
    pub default_kv_cache_quant: KvCacheQuant,
    #[serde(default)]
    pub memory_guardrail: MemoryGuardrailMode,
    #[serde(default)]
    pub auto_start_api_server: bool,
}

impl StudioSettings {
    pub fn resolve_context_length_for(
        &self,
        model: Option<&ModelDescriptor>,
        hardware: Option<&HardwareProfile>,
    ) -> u32 {
        let model_max = model
            .and_then(|m| m.gguf.as_ref())
            .map_or(MAX_CONTEXT_LENGTH, |g| {
                g.context_length.clamp(512, MAX_CONTEXT_LENGTH)
            });
        match self.context_length_policy {
            ContextLengthPolicy::Custom => self
                .default_context_length
                .clamp(512, MAX_CONTEXT_LENGTH)
                .min(model_max),
            ContextLengthPolicy::ModelMaximum => {
                let vram_gib =
                    hardware.map_or(8, |hw| hw.primary_total_vram_bytes() / (1024 * 1024 * 1024));
                let guardrail_cap = if vram_gib >= 24 {
                    MAX_CONTEXT_LENGTH
                } else if vram_gib >= 12 {
                    32_768
                } else {
                    16_384
                };
                model_max.min(guardrail_cap).max(512)
            }
        }
    }

    pub fn default_generation_params(
        &self,
        model: Option<&ModelDescriptor>,
        hardware: Option<&HardwareProfile>,
    ) -> GenerationParams {
        let mut params = GenerationParams::for_model(model);
        params.context_length = self.resolve_context_length_for(model, hardware);
        let trimmed_prompt = self.default_system_prompt.trim();
        params.system_prompt = (!trimmed_prompt.is_empty()).then(|| trimmed_prompt.to_owned());
        params.temperature = self.default_temperature.clamp(0.0, 2.0);
        params.top_p = self.default_top_p.clamp(0.05, 1.0);
        params.min_p = self.default_min_p.clamp(0.0, 1.0);
        params.thinking_enabled =
            self.default_thinking_enabled && model.is_some_and(|m| m.supports_reasoning);
        params.kv_cache_quant = self.default_kv_cache_quant;
        params.flash_attention =
            self.default_flash_attention || self.default_kv_cache_quant.requires_flash_attention();
        params
    }

    pub fn reset_preferences_preserving_paths(&self) -> Self {
        Self {
            llama_binary_path: self.llama_binary_path.clone(),
            ollama_url: self.ollama_url.clone(),
            openai_url: self.openai_url.clone(),
            openai_api_key: self.openai_api_key.clone(),
            active_model_id: self.active_model_id.clone(),
            default_models_dir: self.default_models_dir.clone(),
            api_server_port: self.api_server_port,
            api_server_key: self.api_server_key.clone(),
            last_used_model_id: self.last_used_model_id.clone(),
            ..Self::default()
        }
    }
}

impl fmt::Debug for StudioSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StudioSettings")
            .field("llama_binary_path", &self.llama_binary_path)
            .field("ollama_url", &self.ollama_url)
            .field("openai_url", &self.openai_url)
            .field(
                "openai_api_key",
                &self.openai_api_key.as_ref().map(|_| "<redacted>"),
            )
            .field("active_model_id", &self.active_model_id)
            .field("default_models_dir", &self.default_models_dir)
            .field("api_server_port", &self.api_server_port)
            .field("api_server_cors", &self.api_server_cors)
            .field(
                "api_server_key",
                &self.api_server_key.as_ref().map(|_| "<redacted>"),
            )
            .field("auto_load_last_model", &self.auto_load_last_model)
            .field("eject_model_on_exit", &self.eject_model_on_exit)
            .field("idle_ttl_enabled", &self.idle_ttl_enabled)
            .field("idle_ttl_minutes", &self.idle_ttl_minutes)
            .field("cpu_threads", &self.cpu_threads)
            .field("memory_guardrail", &self.memory_guardrail)
            .finish()
    }
}

impl Default for StudioSettings {
    fn default() -> Self {
        Self {
            llama_binary_path: String::new(),
            ollama_url: "http://127.0.0.1:11434".to_owned(),
            openai_url: "https://api.openai.com/v1".to_owned(),
            openai_api_key: None,
            active_model_id: None,
            default_models_dir: default_models_dir(),
            api_server_port: DEFAULT_API_SERVER_PORT,
            api_server_cors: false,
            api_server_key: None,
            auto_load_last_model: false,
            eject_model_on_exit: true,
            last_used_model_id: None,
            auto_open_downloads_popover: true,
            always_show_preload_panel: true,
            confirm_before_delete: true,
            chat_font_scale: ChatFontScale::Default,
            message_layout_style: MessageLayoutStyle::Bubble,
            expand_chat_full_width: false,
            auto_scroll_while_generating: true,
            expand_reasoning_by_default: false,
            auto_collapse_reasoning_on_answer: true,
            render_markdown_by_default: true,
            show_message_telemetry: true,
            context_length_policy: ContextLengthPolicy::Custom,
            default_context_length: 4096,
            default_system_prompt: String::new(),
            default_temperature: 0.7,
            default_top_p: 0.95,
            default_min_p: 0.05,
            default_thinking_enabled: true,
            max_image_dimension: ImageDimensionLimit::Px2048,
            idle_ttl_enabled: false,
            idle_ttl_minutes: 30,
            cpu_threads: None,
            default_flash_attention: true,
            default_kv_cache_quant: KvCacheQuant::F16,
            memory_guardrail: MemoryGuardrailMode::Balanced,
            auto_start_api_server: false,
        }
    }
}

const fn default_api_port() -> u16 {
    DEFAULT_API_SERVER_PORT
}

const fn default_true() -> bool {
    true
}

const fn default_context_length() -> u32 {
    4096
}

const fn default_temperature() -> f32 {
    0.7
}

const fn default_top_p() -> f32 {
    0.95
}

const fn default_min_p() -> f32 {
    0.05
}

const fn default_idle_ttl_minutes() -> u32 {
    30
}
