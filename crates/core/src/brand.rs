use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ModelBrand {
    Qwen,
    Google,
    Meta,
    DeepSeek,
    Mistral,
    Microsoft,
    Unsloth,
    Ggml,
    Bartowski,
    Nvidia,
    Cohere,
    #[default]
    Community,
}

impl ModelBrand {
    pub const ALL: [Self; 12] = [
        Self::Qwen,
        Self::Google,
        Self::Meta,
        Self::DeepSeek,
        Self::Mistral,
        Self::Microsoft,
        Self::Unsloth,
        Self::Ggml,
        Self::Bartowski,
        Self::Nvidia,
        Self::Cohere,
        Self::Community,
    ];
}

impl fmt::Display for ModelBrand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Qwen => f.write_str("qwen"),
            Self::Google => f.write_str("google"),
            Self::Meta => f.write_str("meta"),
            Self::DeepSeek => f.write_str("deepseek"),
            Self::Mistral => f.write_str("mistral"),
            Self::Microsoft => f.write_str("microsoft"),
            Self::Unsloth => f.write_str("unsloth"),
            Self::Ggml => f.write_str("ggml"),
            Self::Bartowski => f.write_str("bartowski"),
            Self::Nvidia => f.write_str("nvidia"),
            Self::Cohere => f.write_str("cohere"),
            Self::Community => f.write_str("community"),
        }
    }
}
