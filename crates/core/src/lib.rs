#![forbid(unsafe_code)]

pub mod api_server;
pub mod attachments;
pub mod brand;
pub mod chat;
pub mod chat_tree;
pub mod documents;
mod documents_format;
pub mod download;
pub mod engine;
pub mod error;
pub mod export;
pub mod hardware;
pub mod hub;
pub mod kv_cache;
pub mod model;
pub mod presets;
pub mod protocol;
pub mod theme;
pub mod traits;

pub use api_server::{ApiRequestLog, ApiServerConfig, ApiServerStatus, DEFAULT_API_SERVER_PORT};
pub use attachments::{
    ImageAttachment, MAX_ATTACHMENTS_PER_TURN, PendingAttachment, TextAttachment,
    format_prompt_with_attachments, has_valid_image_magic_bytes, infer_fence_language,
    infer_image_mime_type,
};
pub use brand::ModelBrand;
pub use chat::{
    ChatMessage, Conversation, ConversationId, GenerationParams, MAX_CONTEXT_LENGTH, MessageId,
    Role, TokenMetrics,
};
pub use chat_tree::SiblingNav;
pub use documents::{
    DEFAULT_CHUNK_OVERLAP_TOKENS, DEFAULT_CHUNK_TARGET_TOKENS, DocumentChunk, RetrievalSummary,
    attachments_exceed_inline_budget, chunk_document, format_prompt_with_documents,
    format_prompt_with_retrieved_chunks, inline_doc_token_budget, parse_retrieval_badges,
    retrieval_doc_token_budget,
};
pub use download::{DownloadId, DownloadJob, DownloadState};
pub use engine::{EngineBackend, EngineInstallPhase, EngineInstallProgress, TargetOs};
pub use error::CoreError;
pub use export::{
    ExportFormat, export_conversation_json, export_conversation_markdown, sanitize_export_filename,
};
pub use hardware::{GpuDevice, GpuVendor, HardwareProfile, OffloadPlan};
pub use hub::{
    FitVerdict, HubModelDetails, HubModelSummary, HubSearchQuery, HubSortOrder, ModelCapability,
    QuantFile, QuantOption, is_valid_sha256_hex, validate_relative_filename, validate_repo_id,
};
pub use kv_cache::KvCacheQuant;
pub use model::{BackendKind, GgufMetadata, ModelDescriptor};
pub use presets::{
    ContextLevel, ContextMeter, SamplingProfile, SystemPromptPreset, estimate_context_meter,
    estimate_text_tokens,
};
pub use protocol::{
    AppCommand, CancellationToken, CancelledFuture, InferenceRequest, RequestId, StreamEvent,
    UsageStats,
};
pub use theme::ThemeMode;
pub use traits::{BoxFuture, EventSink, HardwareProbe, InferenceProvider, StorageRepository};
