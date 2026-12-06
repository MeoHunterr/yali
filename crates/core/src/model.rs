use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendKind {
    LlamaServerLocal,
    Ollama,
    OpenAiCompatible,
}

impl fmt::Display for BackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LlamaServerLocal => f.write_str("llama_server_local"),
            Self::Ollama => f.write_str("ollama"),
            Self::OpenAiCompatible => f.write_str("openai_compatible"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GgufMetadata {
    pub architecture: String,
    pub parameter_count: u64,
    pub quantization: String,
    pub block_count: u32,
    pub context_length: u32,
    pub file_size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kv_head_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kv_key_length: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kv_value_length: Option<u32>,
}

impl GgufMetadata {
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.architecture.trim().is_empty() {
            return Err(CoreError::Validation(
                "gguf architecture must not be empty".to_owned(),
            ));
        }
        if self.quantization.trim().is_empty() {
            return Err(CoreError::Validation(
                "gguf quantization must not be empty".to_owned(),
            ));
        }
        if self.parameter_count == 0 {
            return Err(CoreError::Validation(
                "gguf parameter_count must be greater than zero".to_owned(),
            ));
        }
        if self.block_count == 0 {
            return Err(CoreError::Validation(
                "gguf block_count must be greater than zero".to_owned(),
            ));
        }
        if self.context_length == 0 {
            return Err(CoreError::Validation(
                "gguf context_length must be greater than zero".to_owned(),
            ));
        }
        if self.file_size_bytes == 0 {
            return Err(CoreError::Validation(
                "gguf file_size_bytes must be greater than zero".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelDescriptor {
    pub id: String,
    pub display_name: String,
    pub backend: BackendKind,
    pub location: String,
    pub gguf: Option<GgufMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mmproj_path: Option<String>,
    pub supports_reasoning: bool,
    #[serde(default)]
    pub supports_vision: bool,
}

impl ModelDescriptor {
    pub fn is_vision_capable(&self) -> bool {
        if !self.supports_vision {
            return false;
        }
        match self.backend {
            BackendKind::LlamaServerLocal => self
                .mmproj_path
                .as_deref()
                .is_some_and(|p| !p.trim().is_empty()),
            BackendKind::Ollama | BackendKind::OpenAiCompatible => true,
        }
    }

    pub fn validate(&self) -> Result<(), CoreError> {
        if self.id.trim().is_empty() {
            return Err(CoreError::Validation(
                "model id must not be empty".to_owned(),
            ));
        }
        if self.display_name.trim().is_empty() {
            return Err(CoreError::Validation(
                "model display_name must not be empty".to_owned(),
            ));
        }
        if self.location.trim().is_empty() {
            return Err(CoreError::Validation(
                "model location must not be empty".to_owned(),
            ));
        }
        if let Some(mmproj) = &self.mmproj_path
            && mmproj.trim().is_empty()
        {
            return Err(CoreError::Validation(
                "model mmproj_path must not be blank when set".to_owned(),
            ));
        }
        if let Some(gguf) = &self.gguf {
            gguf.validate()?;
        }
        Ok(())
    }
}
