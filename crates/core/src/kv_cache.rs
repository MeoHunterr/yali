use std::fmt;

use serde::{Deserialize, Serialize};

/// KV-cache tensor quantization mode for `llama-server` (`--cache-type-k` / `--cache-type-v`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KvCacheQuant {
    #[default]
    F16,
    Q8_0,
    Q4_0,
}

impl KvCacheQuant {
    pub const ALL: [Self; 3] = [Self::F16, Self::Q8_0, Self::Q4_0];

    pub const fn as_cli_arg(self) -> &'static str {
        match self {
            Self::F16 => "f16",
            Self::Q8_0 => "q8_0",
            Self::Q4_0 => "q4_0",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::F16 => "FP16",
            Self::Q8_0 => "Q8_0",
            Self::Q4_0 => "Q4_0",
        }
    }

    pub fn from_db_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "f16" | "fp16" => Some(Self::F16),
            "q8_0" => Some(Self::Q8_0),
            "q4_0" => Some(Self::Q4_0),
            _ => None,
        }
    }

    pub const fn requires_flash_attention(self) -> bool {
        !matches!(self, Self::F16)
    }

    /// Fractional byte multiplier relative to FP16 KV-cache storage (`(numerator, denominator)`).
    pub const fn vram_scale_ratio(self) -> (u128, u128) {
        // GGML Q8_0 packs 32 elements into 34 bytes (~0.531x of 64-byte FP16);
        // GGML Q4_0 packs 32 elements into 18 bytes (~0.281x + metadata/alignment ~0.30x).
        match self {
            Self::F16 => (100, 100),
            Self::Q8_0 => (53, 100),
            Self::Q4_0 => (30, 100),
        }
    }
}

impl fmt::Display for KvCacheQuant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}
