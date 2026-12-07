use yali_core::{
    Conversation, ConversationId, DownloadId, DownloadJob, MessageId, SamplingProfile,
    SystemPromptPreset, ThemeMode,
};

use crate::StorageResult;
use crate::repository::SqliteRepository;
use crate::worker::WorkerCommand;

impl SqliteRepository {
    pub async fn sync_conversation_messages(
        &self,
        conversation: &Conversation,
    ) -> StorageResult<()> {
        let conversation = conversation.clone();
        self.send_async(|reply| WorkerCommand::SyncConversationMessages {
            conversation,
            reply,
        })
        .await
    }

    pub async fn set_active_leaf(
        &self,
        conversation_id: &ConversationId,
        active_leaf_id: Option<MessageId>,
    ) -> StorageResult<()> {
        let conversation_id = conversation_id.clone();
        self.send_async(|reply| WorkerCommand::SetActiveLeaf {
            conversation_id,
            active_leaf_id,
            reply,
        })
        .await
    }

    pub async fn truncate_messages_from(
        &self,
        conversation_id: &ConversationId,
        from_message_id: &MessageId,
        inclusive: bool,
    ) -> StorageResult<u64> {
        let conversation_id = conversation_id.clone();
        let from_message_id = from_message_id.clone();
        self.send_async(|reply| WorkerCommand::TruncateMessagesFrom {
            conversation_id,
            from_message_id,
            inclusive,
            reply,
        })
        .await
    }

    pub async fn fork_conversation(
        &self,
        source_id: &ConversationId,
        up_to_message_id: &MessageId,
        new_id: ConversationId,
        new_title: Option<String>,
        now_unix_ms: i64,
    ) -> StorageResult<Conversation> {
        let source_id = source_id.clone();
        let up_to_message_id = up_to_message_id.clone();
        self.send_async(|reply| WorkerCommand::ForkConversation {
            source_id,
            up_to_message_id,
            new_id,
            new_title,
            now_unix_ms,
            reply,
        })
        .await
    }

    pub async fn upsert_prompt_preset(&self, preset: &SystemPromptPreset) -> StorageResult<()> {
        let preset = preset.clone();
        self.send_async(|reply| WorkerCommand::UpsertPromptPreset { preset, reply })
            .await
    }

    pub async fn list_prompt_presets(&self) -> StorageResult<Vec<SystemPromptPreset>> {
        self.send_async(|reply| WorkerCommand::ListPromptPresets { reply })
            .await
    }

    pub async fn delete_prompt_preset(&self, id: &str) -> StorageResult<()> {
        let id = id.to_owned();
        self.send_async(|reply| WorkerCommand::DeletePromptPreset { id, reply })
            .await
    }

    pub async fn upsert_sampling_profile(&self, profile: &SamplingProfile) -> StorageResult<()> {
        let profile = profile.clone();
        self.send_async(|reply| WorkerCommand::UpsertSamplingProfile { profile, reply })
            .await
    }

    pub async fn list_sampling_profiles(&self) -> StorageResult<Vec<SamplingProfile>> {
        self.send_async(|reply| WorkerCommand::ListSamplingProfiles { reply })
            .await
    }

    pub async fn delete_sampling_profile(&self, id: &str) -> StorageResult<()> {
        let id = id.to_owned();
        self.send_async(|reply| WorkerCommand::DeleteSamplingProfile { id, reply })
            .await
    }

    pub async fn upsert_download(&self, job: &DownloadJob) -> StorageResult<()> {
        let job = Box::new(job.clone());
        self.send_async(|reply| WorkerCommand::UpsertDownload { job, reply })
            .await
    }

    pub async fn get_download(&self, id: &DownloadId) -> StorageResult<Option<DownloadJob>> {
        let id = id.clone();
        self.send_async(|reply| WorkerCommand::GetDownload { id, reply })
            .await
    }

    pub async fn list_downloads(&self) -> StorageResult<Vec<DownloadJob>> {
        self.send_async(|reply| WorkerCommand::ListDownloads { reply })
            .await
    }

    pub async fn recover_interrupted_downloads(&self) -> StorageResult<Vec<DownloadJob>> {
        self.send_async(|reply| WorkerCommand::RecoverDownloads { reply })
            .await
    }

    pub async fn delete_download(&self, id: &DownloadId) -> StorageResult<()> {
        let id = id.clone();
        self.send_async(|reply| WorkerCommand::DeleteDownload { id, reply })
            .await
    }

    pub async fn save_hf_token(&self, token: Option<&str>) -> StorageResult<()> {
        let token = token.map(str::to_owned);
        self.send_async(|reply| WorkerCommand::SaveHfToken { token, reply })
            .await
    }

    pub async fn load_hf_token(&self) -> StorageResult<Option<String>> {
        self.send_async(|reply| WorkerCommand::LoadHfToken { reply })
            .await
    }

    pub async fn save_llama_binary_path(&self, path: Option<&str>) -> StorageResult<()> {
        let path = path.map(str::to_owned);
        self.send_async(|reply| WorkerCommand::SaveLlamaBinaryPath { path, reply })
            .await
    }

    pub async fn load_llama_binary_path(&self) -> StorageResult<Option<String>> {
        self.send_async(|reply| WorkerCommand::LoadLlamaBinaryPath { reply })
            .await
    }

    pub async fn save_theme_mode(&self, mode: ThemeMode) -> StorageResult<()> {
        self.send_async(|reply| WorkerCommand::SaveThemeMode { mode, reply })
            .await
    }

    pub async fn load_theme_mode(&self) -> StorageResult<ThemeMode> {
        self.send_async(|reply| WorkerCommand::LoadThemeMode { reply })
            .await
    }

    pub async fn save_auto_load_last_model(&self, enabled: bool) -> StorageResult<()> {
        self.send_async(|reply| WorkerCommand::SaveAutoLoadLastModel { enabled, reply })
            .await
    }

    pub async fn load_auto_load_last_model(&self) -> StorageResult<bool> {
        self.send_async(|reply| WorkerCommand::LoadAutoLoadLastModel { reply })
            .await
    }

    pub async fn save_eject_model_on_exit(&self, enabled: bool) -> StorageResult<()> {
        self.send_async(|reply| WorkerCommand::SaveEjectModelOnExit { enabled, reply })
            .await
    }

    pub async fn load_eject_model_on_exit(&self) -> StorageResult<bool> {
        self.send_async(|reply| WorkerCommand::LoadEjectModelOnExit { reply })
            .await
    }

    pub async fn save_last_used_model_id(&self, model_id: Option<&str>) -> StorageResult<()> {
        let model_id = model_id.map(str::to_owned);
        self.send_async(|reply| WorkerCommand::SaveLastUsedModelId { model_id, reply })
            .await
    }

    pub async fn load_last_used_model_id(&self) -> StorageResult<Option<String>> {
        self.send_async(|reply| WorkerCommand::LoadLastUsedModelId { reply })
            .await
    }
}
