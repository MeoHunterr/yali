use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ConversationId(String);

impl ConversationId {
    /// Creates a validated non-empty conversation identifier.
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
    /// Creates a validated non-empty message identifier.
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
    pub reasoning_content: Option<String>,
    pub metrics: Option<TokenMetrics>,
    pub created_at_unix_ms: i64,
}

impl ChatMessage {
    /// Validates message identifier invariants.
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
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GenerationParams {
    pub temperature: f32,
    pub top_p: f32,
    pub max_tokens: Option<u32>,
    pub context_length: u32,
    pub system_prompt: Option<String>,
}

impl Default for GenerationParams {
    fn default() -> Self {
        Self {
            temperature: 0.7,
            top_p: 0.9,
            max_tokens: None,
            context_length: 4096,
            system_prompt: None,
        }
    }
}

impl GenerationParams {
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
        if self.max_tokens == Some(0) {
            return Err(CoreError::Validation(
                "max_tokens must be greater than zero when set".to_owned(),
            ));
        }
        if self.context_length == 0 {
            return Err(CoreError::Validation(
                "context_length must be greater than zero".to_owned(),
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
}
