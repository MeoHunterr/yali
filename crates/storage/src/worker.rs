use tokio::sync::oneshot;
use yali_core::{
    ChatMessage, Conversation, ConversationId, DownloadId, DownloadJob, MessageId, ModelDescriptor,
    SamplingProfile, SystemPromptPreset, ThemeMode,
};

use crate::StorageResult;
use crate::db::Database;

pub(crate) enum WorkerCommand {
    SaveConversation {
        conversation: Conversation,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    SyncConversationMessages {
        conversation: Conversation,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    SetActiveLeaf {
        conversation_id: ConversationId,
        active_leaf_id: Option<MessageId>,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    LoadConversation {
        id: ConversationId,
        reply: oneshot::Sender<StorageResult<Option<Conversation>>>,
    },
    ListConversations {
        reply: oneshot::Sender<StorageResult<Vec<Conversation>>>,
    },
    DeleteConversation {
        id: ConversationId,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    AppendMessage {
        message: ChatMessage,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    TruncateMessagesFrom {
        conversation_id: ConversationId,
        from_message_id: MessageId,
        inclusive: bool,
        reply: oneshot::Sender<StorageResult<u64>>,
    },
    ForkConversation {
        source_id: ConversationId,
        up_to_message_id: MessageId,
        new_id: ConversationId,
        new_title: Option<String>,
        now_unix_ms: i64,
        reply: oneshot::Sender<StorageResult<Conversation>>,
    },
    CountMessages {
        reply: oneshot::Sender<StorageResult<u64>>,
    },
    SearchConversations {
        query: String,
        reply: oneshot::Sender<StorageResult<Vec<Conversation>>>,
    },
    UpsertModel {
        model: ModelDescriptor,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    GetModel {
        id: String,
        reply: oneshot::Sender<StorageResult<Option<ModelDescriptor>>>,
    },
    ListModels {
        reply: oneshot::Sender<StorageResult<Vec<ModelDescriptor>>>,
    },
    DeleteModel {
        id: String,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    SaveSetting {
        key: String,
        value_json: String,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    LoadSetting {
        key: String,
        reply: oneshot::Sender<StorageResult<Option<String>>>,
    },
    DeleteSetting {
        key: String,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    ListSettings {
        reply: oneshot::Sender<StorageResult<Vec<(String, serde_json::Value)>>>,
    },
    SchemaVersion {
        reply: oneshot::Sender<StorageResult<u32>>,
    },
    UpsertPromptPreset {
        preset: SystemPromptPreset,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    ListPromptPresets {
        reply: oneshot::Sender<StorageResult<Vec<SystemPromptPreset>>>,
    },
    DeletePromptPreset {
        id: String,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    UpsertSamplingProfile {
        profile: SamplingProfile,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    ListSamplingProfiles {
        reply: oneshot::Sender<StorageResult<Vec<SamplingProfile>>>,
    },
    DeleteSamplingProfile {
        id: String,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    UpsertDownload {
        job: Box<DownloadJob>,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    GetDownload {
        id: DownloadId,
        reply: oneshot::Sender<StorageResult<Option<DownloadJob>>>,
    },
    ListDownloads {
        reply: oneshot::Sender<StorageResult<Vec<DownloadJob>>>,
    },
    RecoverDownloads {
        reply: oneshot::Sender<StorageResult<Vec<DownloadJob>>>,
    },
    DeleteDownload {
        id: DownloadId,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    SaveHfToken {
        token: Option<String>,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    LoadHfToken {
        reply: oneshot::Sender<StorageResult<Option<String>>>,
    },
    SaveLlamaBinaryPath {
        path: Option<String>,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    LoadLlamaBinaryPath {
        reply: oneshot::Sender<StorageResult<Option<String>>>,
    },
    SaveThemeMode {
        mode: ThemeMode,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    LoadThemeMode {
        reply: oneshot::Sender<StorageResult<ThemeMode>>,
    },
    SaveAutoLoadLastModel {
        enabled: bool,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    LoadAutoLoadLastModel {
        reply: oneshot::Sender<StorageResult<bool>>,
    },
    SaveEjectModelOnExit {
        enabled: bool,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    LoadEjectModelOnExit {
        reply: oneshot::Sender<StorageResult<bool>>,
    },
    SaveLastUsedModelId {
        model_id: Option<String>,
        reply: oneshot::Sender<StorageResult<()>>,
    },
    LoadLastUsedModelId {
        reply: oneshot::Sender<StorageResult<Option<String>>>,
    },
}

pub(crate) fn handle_command(db: &mut Database, cmd: WorkerCommand) {
    match cmd {
        WorkerCommand::SaveConversation {
            conversation,
            reply,
        } => {
            let _ = reply.send(db.save_conversation(&conversation));
        }
        WorkerCommand::LoadConversation { id, reply } => {
            let _ = reply.send(db.load_conversation(&id));
        }
        WorkerCommand::ListConversations { reply } => {
            let _ = reply.send(db.list_conversations());
        }
        WorkerCommand::DeleteConversation { id, reply } => {
            let _ = reply.send(db.delete_conversation(&id));
        }
        WorkerCommand::AppendMessage { message, reply } => {
            let _ = reply.send(db.append_message(&message));
        }
        WorkerCommand::CountMessages { reply } => {
            let _ = reply.send(db.count_messages());
        }
        WorkerCommand::SearchConversations { query, reply } => {
            let _ = reply.send(db.search_conversations(&query));
        }
        other => handle_branch_command(db, other),
    }
}

fn handle_branch_command(db: &mut Database, cmd: WorkerCommand) {
    match cmd {
        WorkerCommand::SyncConversationMessages {
            conversation,
            reply,
        } => {
            let _ = reply.send(db.sync_conversation_messages(&conversation));
        }
        WorkerCommand::SetActiveLeaf {
            conversation_id,
            active_leaf_id,
            reply,
        } => {
            let _ = reply.send(db.set_active_leaf(&conversation_id, active_leaf_id.as_ref()));
        }
        WorkerCommand::TruncateMessagesFrom {
            conversation_id,
            from_message_id,
            inclusive,
            reply,
        } => {
            let _ = reply.send(db.truncate_messages_from(
                &conversation_id,
                &from_message_id,
                inclusive,
            ));
        }
        WorkerCommand::ForkConversation {
            source_id,
            up_to_message_id,
            new_id,
            new_title,
            now_unix_ms,
            reply,
        } => {
            let _ = reply.send(db.fork_conversation(
                &source_id,
                &up_to_message_id,
                new_id,
                new_title,
                now_unix_ms,
            ));
        }
        other => handle_registry_command(db, other),
    }
}

fn handle_registry_command(db: &mut Database, cmd: WorkerCommand) {
    match cmd {
        WorkerCommand::UpsertModel { model, reply } => {
            let _ = reply.send(db.upsert_model(&model));
        }
        WorkerCommand::GetModel { id, reply } => {
            let _ = reply.send(db.get_model(&id));
        }
        WorkerCommand::ListModels { reply } => {
            let _ = reply.send(db.list_models());
        }
        WorkerCommand::DeleteModel { id, reply } => {
            let _ = reply.send(db.delete_model(&id));
        }
        WorkerCommand::SaveSetting {
            key,
            value_json,
            reply,
        } => {
            let _ = reply.send(db.save_setting_raw(&key, &value_json));
        }
        WorkerCommand::LoadSetting { key, reply } => {
            let _ = reply.send(db.load_setting_raw(&key));
        }
        WorkerCommand::DeleteSetting { key, reply } => {
            let _ = reply.send(db.delete_setting(&key));
        }
        WorkerCommand::ListSettings { reply } => {
            let _ = reply.send(db.list_settings());
        }
        WorkerCommand::SchemaVersion { reply } => {
            let _ = reply.send(db.schema_version());
        }
        other => handle_presets_and_downloads(db, other),
    }
}

fn handle_presets_and_downloads(db: &mut Database, cmd: WorkerCommand) {
    match cmd {
        WorkerCommand::UpsertPromptPreset { preset, reply } => {
            let _ = reply.send(db.upsert_prompt_preset(&preset));
        }
        WorkerCommand::ListPromptPresets { reply } => {
            let _ = reply.send(db.list_prompt_presets());
        }
        WorkerCommand::DeletePromptPreset { id, reply } => {
            let _ = reply.send(db.delete_prompt_preset(&id));
        }
        WorkerCommand::UpsertSamplingProfile { profile, reply } => {
            let _ = reply.send(db.upsert_sampling_profile(&profile));
        }
        WorkerCommand::ListSamplingProfiles { reply } => {
            let _ = reply.send(db.list_sampling_profiles());
        }
        WorkerCommand::DeleteSamplingProfile { id, reply } => {
            let _ = reply.send(db.delete_sampling_profile(&id));
        }
        other => handle_download_command(db, other),
    }
}

fn handle_download_command(db: &mut Database, cmd: WorkerCommand) {
    match cmd {
        WorkerCommand::UpsertDownload { job, reply } => {
            let _ = reply.send(db.upsert_download(&job));
        }
        WorkerCommand::GetDownload { id, reply } => {
            let _ = reply.send(db.get_download(&id));
        }
        WorkerCommand::ListDownloads { reply } => {
            let _ = reply.send(db.list_downloads());
        }
        WorkerCommand::RecoverDownloads { reply } => {
            let _ = reply.send(db.recover_interrupted_downloads());
        }
        WorkerCommand::DeleteDownload { id, reply } => {
            let _ = reply.send(db.delete_download(&id));
        }
        WorkerCommand::SaveHfToken { token, reply } => {
            let _ = reply.send(db.save_hf_token(token.as_deref()));
        }
        WorkerCommand::LoadHfToken { reply } => {
            let _ = reply.send(db.load_hf_token());
        }
        WorkerCommand::SaveLlamaBinaryPath { path, reply } => {
            let _ = reply.send(db.save_llama_binary_path(path.as_deref()));
        }
        WorkerCommand::LoadLlamaBinaryPath { reply } => {
            let _ = reply.send(db.load_llama_binary_path());
        }
        WorkerCommand::SaveThemeMode { mode, reply } => {
            let _ = reply.send(db.save_theme_mode(mode));
        }
        WorkerCommand::LoadThemeMode { reply } => {
            let _ = reply.send(db.load_theme_mode());
        }
        other => handle_lifecycle_command(db, other),
    }
}

fn handle_lifecycle_command(db: &mut Database, cmd: WorkerCommand) {
    match cmd {
        WorkerCommand::SaveAutoLoadLastModel { enabled, reply } => {
            let _ = reply.send(db.save_auto_load_last_model(enabled));
        }
        WorkerCommand::LoadAutoLoadLastModel { reply } => {
            let _ = reply.send(db.load_auto_load_last_model());
        }
        WorkerCommand::SaveEjectModelOnExit { enabled, reply } => {
            let _ = reply.send(db.save_eject_model_on_exit(enabled));
        }
        WorkerCommand::LoadEjectModelOnExit { reply } => {
            let _ = reply.send(db.load_eject_model_on_exit());
        }
        WorkerCommand::SaveLastUsedModelId { model_id, reply } => {
            let _ = reply.send(db.save_last_used_model_id(model_id.as_deref()));
        }
        WorkerCommand::LoadLastUsedModelId { reply } => {
            let _ = reply.send(db.load_last_used_model_id());
        }
        _ => {}
    }
}
