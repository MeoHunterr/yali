pub mod chat;
pub mod error;
pub mod hardware;
pub mod model;
pub mod protocol;
pub mod traits;

pub use chat::{
    ChatMessage, Conversation, ConversationId, GenerationParams, MessageId, Role, TokenMetrics,
};
pub use error::CoreError;
pub use hardware::{GpuDevice, GpuVendor, HardwareProfile, OffloadPlan};
pub use model::{BackendKind, GgufMetadata, ModelDescriptor};
pub use protocol::{
    AppCommand, CancellationToken, CancelledFuture, InferenceRequest, RequestId, StreamEvent,
    UsageStats,
};
pub use traits::{BoxFuture, EventSink, HardwareProbe, InferenceProvider, StorageRepository};
