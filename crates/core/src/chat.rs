use std::fmt;

use serde::{Deserialize, Serialize};

use crate::attachments::{ImageAttachment, MAX_ATTACHMENTS_PER_TURN};
use crate::error::CoreError;
use crate::kv_cache::KvCacheQuant;
use crate::model::ModelDescriptor;

pub const MAX_CONTEXT_LENGTH: u32 = 262_144;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ConversationId(String);

impl ConversationId {
    pub fn new(id: impl Into<String>) -> Result<Self, CoreError> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(CoreError::Validation(
                "conversation id must not be empty".to_owned(),
            ));
        }
        Ok(Self(id))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ConversationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for ConversationId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MessageId(String);

impl MessageId {
    pub fn new(id: impl Into<String>) -> Result<Self, CoreError> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(CoreError::Validation(
                "message id must not be empty".to_owned(),
            ));
        }
        Ok(Self(id))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for MessageId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    System,
    User,
    Assistant,
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::System => f.write_str("system"),
            Self::User => f.write_str("user"),
            Self::Assistant => f.write_str("assistant"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TokenMetrics {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub tokens_per_second: f64,
    pub elapsed_ms: u64,
}

impl TokenMetrics {
    pub fn total_tokens(&self) -> u32 {
        self.prompt_tokens.saturating_add(self.completion_tokens)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: MessageId,
    pub conversation_id: ConversationId,
    pub role: Role,
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImageAttachment>,
    pub reasoning_content: Option<String>,
    pub metrics: Option<TokenMetrics>,
    pub created_at_unix_ms: i64,
}

impl ChatMessage {
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.id.as_str().trim().is_empty() {
            return Err(CoreError::Validation(
                "message id must not be empty".to_owned(),
            ));
        }
        if self.conversation_id.as_str().trim().is_empty() {
            return Err(CoreError::Validation(
                "conversation id must not be empty".to_owned(),
            ));
        }
        if self.images.len() > MAX_ATTACHMENTS_PER_TURN {
            return Err(CoreError::Validation(format!(
                "message exceeds maximum of {MAX_ATTACHMENTS_PER_TURN} image attachments"
            )));
        }
        for img in &self.images {
            img.validate()?;
        }
        Ok(())
    }
}

const fn default_min_p() -> f32 {
    0.05
}

const fn default_repeat_penalty() -> f32 {
    1.0
}

const fn default_vision_enabled() -> bool {
    true
}

const fn default_flash_attention() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GenerationParams {
    pub temperature: f32,
    pub top_p: f32,
    #[serde(default = "default_min_p")]
    pub min_p: f32,
    #[serde(default = "default_repeat_penalty")]
    pub repeat_penalty: f32,
    pub max_tokens: Option<u32>,
    pub context_length: u32,
    #[serde(default)]
    pub seed: Option<i64>,
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub thinking_enabled: bool,
    #[serde(default = "default_vision_enabled")]
    pub vision_enabled: bool,
    #[serde(default = "default_flash_attention")]
    pub flash_attention: bool,
    #[serde(default)]
    pub kv_cache_quant: KvCacheQuant,
}

impl Default for GenerationParams {
    fn default() -> Self {
        Self {
            temperature: 0.7,
            top_p: 0.9,
            min_p: default_min_p(),
            repeat_penalty: default_repeat_penalty(),
            max_tokens: None,
            context_length: 4096,
            seed: None,
            system_prompt: None,
            thinking_enabled: false,
            vision_enabled: true,
            flash_attention: default_flash_attention(),
            kv_cache_quant: KvCacheQuant::F16,
        }
    }
}

impl GenerationParams {
    pub fn for_model(model: Option<&ModelDescriptor>) -> Self {
        Self {
            thinking_enabled: model.is_some_and(|m| m.supports_reasoning),
            vision_enabled: model.is_some_and(ModelDescriptor::is_vision_capable),
            ..Self::default()
        }
    }

    pub const fn effective_flash_attention(&self) -> bool {
        self.flash_attention || self.kv_cache_quant.requires_flash_attention()
    }

    /// Validates sampling bounds and context limits before dispatching inference.
    pub fn validate(&self) -> Result<(), CoreError> {
        if !self.temperature.is_finite() || !(0.0..=2.0).contains(&self.temperature) {
            return Err(CoreError::Validation(
                "temperature must be finite and within 0.0..=2.0".to_owned(),
            ));
        }
        if !self.top_p.is_finite() || self.top_p <= 0.0 || self.top_p > 1.0 {
            return Err(CoreError::Validation(
                "top_p must be finite and within (0.0, 1.0]".to_owned(),
            ));
        }
        if !self.min_p.is_finite() || !(0.0..=1.0).contains(&self.min_p) {
            return Err(CoreError::Validation(
                "min_p must be finite and within 0.0..=1.0".to_owned(),
            ));
        }
        if !self.repeat_penalty.is_finite()
            || self.repeat_penalty <= 0.0
            || self.repeat_penalty > 3.0
        {
            return Err(CoreError::Validation(
                "repeat_penalty must be finite and within (0.0, 3.0]".to_owned(),
            ));
        }
        if self.max_tokens == Some(0) {
            return Err(CoreError::Validation(
                "max_tokens must be greater than zero when set".to_owned(),
            ));
        }
        if self.context_length == 0 || self.context_length > MAX_CONTEXT_LENGTH {
            return Err(CoreError::Validation(format!(
                "context_length must be within 1..={MAX_CONTEXT_LENGTH}"
            )));
        }
        if let Some(seed) = self.seed
            && seed < 0
        {
            return Err(CoreError::Validation(
                "seed must be non-negative when set".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Conversation {
    pub id: ConversationId,
    pub title: String,
    pub model_id: Option<String>,
    pub params: GenerationParams,
    pub messages: Vec<ChatMessage>,
    pub created_at_unix_ms: i64,
    pub updated_at_unix_ms: i64,
}

impl Conversation {
    /// Validates conversation timestamps, generation parameters, and message ownership.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.id.as_str().trim().is_empty() {
            return Err(CoreError::Validation(
                "conversation id must not be empty".to_owned(),
            ));
        }
        self.params.validate()?;
        if self.updated_at_unix_ms < self.created_at_unix_ms {
            return Err(CoreError::Validation(
                "updated_at_unix_ms must be >= created_at_unix_ms".to_owned(),
            ));
        }
        for message in &self.messages {
            message.validate()?;
            if message.conversation_id != self.id {
                return Err(CoreError::Validation(
                    "message conversation_id does not match parent conversation".to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// Clones conversation history up to and including `up_to_message_id` into a new conversation.
    pub fn fork_up_to(
        &self,
        up_to_message_id: &MessageId,
        new_id: ConversationId,
        new_title: Option<String>,
        now_unix_ms: i64,
    ) -> Result<Self, CoreError> {
        let pos = self
            .messages
            .iter()
            .position(|m| &m.id == up_to_message_id)
            .ok_or_else(|| CoreError::NotFound {
                entity: "message".to_owned(),
                id: up_to_message_id.to_string(),
            })?;
        let mut messages = Vec::with_capacity(pos + 1);
        for (idx, src) in self.messages[..=pos].iter().enumerate() {
            let mut cloned = src.clone();
            cloned.id = MessageId::new(format!("{new_id}-m-{}", idx + 1))?;
            cloned.conversation_id = new_id.clone();
            messages.push(cloned);
        }
        let title = new_title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| {
                let base = if self.title.trim().is_empty() {
                    "Untitled"
                } else {
                    self.title.trim()
                };
                format!("{base} (Fork)")
            });
        let forked = Self {
            id: new_id,
            title,
            model_id: self.model_id.clone(),
            params: self.params.clone(),
            messages,
            created_at_unix_ms: now_unix_ms,
            updated_at_unix_ms: now_unix_ms,
        };
        forked.validate()?;
        Ok(forked)
    }

    /// Truncates messages starting at `from_message_id` (inclusive) or strictly after it.
    pub fn truncate_from(
        &mut self,
        from_message_id: &MessageId,
        inclusive: bool,
    ) -> Result<usize, CoreError> {
        let pos = self
            .messages
            .iter()
            .position(|m| &m.id == from_message_id)
            .ok_or_else(|| CoreError::NotFound {
                entity: "message".to_owned(),
                id: from_message_id.to_string(),
            })?;
        let keep_len = if inclusive { pos } else { pos + 1 };
        let removed = self.messages.len().saturating_sub(keep_len);
        self.messages.truncate(keep_len);
        Ok(removed)
    }
}
