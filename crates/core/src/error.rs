use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::model::BackendKind;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
pub enum CoreError {
    #[error("validation error: {0}")]
    Validation(String),

    #[error("{entity} not found: {id}")]
    NotFound { entity: String, id: String },

    #[error("{kind} backend error: {message}")]
    Backend { kind: BackendKind, message: String },

    #[error("storage error: {0}")]
    Storage(String),

    #[error("hardware error: {0}")]
    Hardware(String),

    #[error("hub error: {0}")]
    Hub(String),

    #[error("download error: {0}")]
    Download(String),

    #[error("operation cancelled")]
    Cancelled,

    #[error("event channel closed")]
    ChannelClosed,

    #[error("serialization error: {0}")]
    Serialization(String),

    #[error("timeout: {0}")]
    Timeout(String),
}
