use thiserror::Error;
use yali_core::CoreError;

#[derive(Debug, Error)]
pub enum HubError {
    #[error(transparent)]
    Core(#[from] CoreError),

    #[error("hub HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("hub HTTP {status} on {endpoint}: {message}")]
    HttpStatus {
        status: u16,
        endpoint: String,
        message: String,
    },

    #[error("hub I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("hub JSON error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("hub JSON decode error on {endpoint}: {message} (body: {snippet})")]
    Decode {
        endpoint: String,
        message: String,
        snippet: String,
    },

    #[error("sha256 mismatch for {filename}: expected {expected}, got {actual}")]
    IntegrityMismatch {
        filename: String,
        expected: String,
        actual: String,
    },

    #[error("byte size mismatch for {filename}: expected {expected}, got {actual}")]
    SizeMismatch {
        filename: String,
        expected: u64,
        actual: u64,
    },

    #[error("worker task failed: {0}")]
    TaskJoin(String),
}

impl From<HubError> for CoreError {
    fn from(err: HubError) -> Self {
        match err {
            HubError::Core(core_err) => core_err,
            HubError::Serialization(json_err) => CoreError::Serialization(json_err.to_string()),
            HubError::Decode { .. } => CoreError::Serialization(err.to_string()),
            HubError::Http(req_err) if req_err.is_timeout() => {
                CoreError::Timeout(req_err.to_string())
            }
            HubError::HttpStatus {
                status: 404,
                endpoint,
                ..
            } => CoreError::NotFound {
                entity: "hub_resource".to_owned(),
                id: endpoint,
            },
            HubError::IntegrityMismatch { .. }
            | HubError::SizeMismatch { .. }
            | HubError::Io(_)
            | HubError::TaskJoin(_) => CoreError::Download(err.to_string()),
            HubError::Http(_) | HubError::HttpStatus { .. } => CoreError::Hub(err.to_string()),
        }
    }
}
