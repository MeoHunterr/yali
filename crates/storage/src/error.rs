use thiserror::Error;
use yali_core::CoreError;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error(transparent)]
    Core(#[from] CoreError),

    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("json error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("unsupported schema version {found} (max supported: {max_supported})")]
    UnsupportedSchemaVersion { found: u32, max_supported: u32 },

    #[error("invalid migration sequence: expected version {expected}, found {found}")]
    InvalidMigrationSequence { expected: u32, found: u32 },

    #[error("corrupt stored data: {0}")]
    CorruptData(String),

    #[error("storage worker channel closed")]
    ChannelClosed,

    #[error("failed to spawn storage worker thread: {0}")]
    WorkerSpawn(std::io::Error),
}

impl From<StorageError> for CoreError {
    fn from(err: StorageError) -> Self {
        match err {
            StorageError::Core(core_err) => core_err,
            StorageError::Serialization(json_err) => CoreError::Serialization(json_err.to_string()),
            StorageError::ChannelClosed => CoreError::ChannelClosed,
            other => CoreError::Storage(other.to_string()),
        }
    }
}
