pub mod chat;
pub mod download;
pub mod error;
pub mod hardware;
pub mod hub;
pub mod model;
pub mod protocol;
pub mod traits;

pub use chat::{
    ChatMessage, Conversation, ConversationId, GenerationParams, MessageId, Role, TokenMetrics,
};
pub use download::{DownloadId, DownloadJob, DownloadState};
pub use error::CoreError;
pub use hardware::{GpuDevice, GpuVendor, HardwareProfile, OffloadPlan};
pub use hub::{
    FitVerdict, HubModelDetails, HubModelSummary, HubSearchQuery, HubSortOrder, ModelCapability,
    QuantFile, QuantOption, is_valid_sha256_hex, validate_relative_filename, validate_repo_id,
};
pub use model::{BackendKind, GgufMetadata, ModelDescriptor};
pub use protocol::{
    AppCommand, CancellationToken, CancelledFuture, InferenceRequest, RequestId, StreamEvent,
    UsageStats,
};
pub use traits::{BoxFuture, EventSink, HardwareProbe, InferenceProvider, StorageRepository};
