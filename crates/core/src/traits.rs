use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::chat::{ChatMessage, Conversation, ConversationId};
use crate::download::{DownloadId, DownloadJob};
use crate::error::CoreError;
use crate::hardware::{HardwareProfile, OffloadPlan};
use crate::model::{BackendKind, GgufMetadata, ModelDescriptor};
use crate::protocol::{CancellationToken, InferenceRequest, StreamEvent};
use crate::theme::ThemeMode;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Probes host memory and GPU capabilities and computes GGUF layer offload plans.
pub trait HardwareProbe: Send + Sync {
    fn probe(&self) -> Result<HardwareProfile, CoreError>;

    fn plan_offload(
        &self,
        profile: &HardwareProfile,
        metadata: &GgufMetadata,
        context_length: u32,
    ) -> Result<OffloadPlan, CoreError>;
}

/// Persists conversations, messages, downloads, settings, and registered model descriptors.
pub trait StorageRepository: Send + Sync {
    fn save_conversation(&self, conversation: &Conversation) -> Result<(), CoreError>;
    fn load_conversation(&self, id: &ConversationId) -> Result<Option<Conversation>, CoreError>;
    fn list_conversations(&self) -> Result<Vec<Conversation>, CoreError>;
    fn delete_conversation(&self, id: &ConversationId) -> Result<(), CoreError>;
    fn append_message(&self, message: &ChatMessage) -> Result<(), CoreError>;
    fn upsert_model(&self, model: &ModelDescriptor) -> Result<(), CoreError>;
    fn list_models(&self) -> Result<Vec<ModelDescriptor>, CoreError>;
    fn upsert_download(&self, job: &DownloadJob) -> Result<(), CoreError>;
    fn get_download(&self, id: &DownloadId) -> Result<Option<DownloadJob>, CoreError>;
    fn list_downloads(&self) -> Result<Vec<DownloadJob>, CoreError>;
    fn delete_download(&self, id: &DownloadId) -> Result<(), CoreError>;
    fn save_hf_token(&self, token: Option<&str>) -> Result<(), CoreError>;
    fn load_hf_token(&self) -> Result<Option<String>, CoreError>;
    fn save_llama_binary_path(&self, path: Option<&str>) -> Result<(), CoreError>;
    fn load_llama_binary_path(&self) -> Result<Option<String>, CoreError>;
    fn save_theme_mode(&self, mode: ThemeMode) -> Result<(), CoreError>;
    fn load_theme_mode(&self) -> Result<ThemeMode, CoreError>;
    fn save_auto_load_last_model(&self, _enabled: bool) -> Result<(), CoreError> {
        Ok(())
    }
    fn load_auto_load_last_model(&self) -> Result<bool, CoreError> {
        Ok(false)
    }
    fn save_eject_model_on_exit(&self, _enabled: bool) -> Result<(), CoreError> {
        Ok(())
    }
    fn load_eject_model_on_exit(&self) -> Result<bool, CoreError> {
        Ok(true)
    }
    fn save_last_used_model_id(&self, _model_id: Option<&str>) -> Result<(), CoreError> {
        Ok(())
    }
    fn load_last_used_model_id(&self) -> Result<Option<String>, CoreError> {
        Ok(None)
    }
}

/// Backpressure-aware asynchronous sink receiving streaming inference events.
pub trait EventSink: Send + Sync {
    fn send(&self, event: StreamEvent) -> BoxFuture<'_, Result<(), CoreError>>;
}

/// Asynchronous streaming inference provider supporting cooperative cancellation.
pub trait InferenceProvider: Send + Sync {
    fn kind(&self) -> BackendKind;

    fn health_check(&self) -> BoxFuture<'_, Result<(), CoreError>>;

    fn list_models(&self) -> BoxFuture<'_, Result<Vec<ModelDescriptor>, CoreError>>;

    fn stream_chat(
        &self,
        request: InferenceRequest,
        sink: Arc<dyn EventSink>,
        cancel: CancellationToken,
    ) -> BoxFuture<'_, Result<(), CoreError>>;
}
