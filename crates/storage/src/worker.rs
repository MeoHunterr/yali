use tokio::sync::oneshot;
use yali_core::{
    ChatMessage, Conversation, ConversationId, DownloadId, DownloadJob, ModelDescriptor,
};

use crate::StorageResult;
use crate::db::Database;

pub(crate) enum WorkerCommand {
    SaveConversation {
        conversation: Conversation,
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
}

pub(crate) fn handle_command(db: &mut Database, cmd: WorkerCommand) {
    match cmd {
        WorkerCommand::SaveConversation {
            conversation,
            reply,
        } => {
            let _ = reply.send(db.save_conversation(&conversation).map_err(Into::into));
        }
        WorkerCommand::LoadConversation { id, reply } => {
            let _ = reply.send(db.load_conversation(&id).map_err(Into::into));
        }
        WorkerCommand::ListConversations { reply } => {
            let _ = reply.send(db.list_conversations().map_err(Into::into));
        }
        WorkerCommand::DeleteConversation { id, reply } => {
            let _ = reply.send(db.delete_conversation(&id).map_err(Into::into));
        }
        WorkerCommand::AppendMessage { message, reply } => {
            let _ = reply.send(db.append_message(&message).map_err(Into::into));
        }
        WorkerCommand::CountMessages { reply } => {
            let _ = reply.send(db.count_messages().map_err(Into::into));
        }
        WorkerCommand::SearchConversations { query, reply } => {
            let _ = reply.send(db.search_conversations(&query).map_err(Into::into));
        }
        other => handle_registry_command(db, other),
    }
}

fn handle_registry_command(db: &mut Database, cmd: WorkerCommand) {
    match cmd {
        WorkerCommand::UpsertModel { model, reply } => {
            let _ = reply.send(db.upsert_model(&model).map_err(Into::into));
        }
        WorkerCommand::GetModel { id, reply } => {
            let _ = reply.send(db.get_model(&id).map_err(Into::into));
        }
        WorkerCommand::ListModels { reply } => {
            let _ = reply.send(db.list_models().map_err(Into::into));
        }
        WorkerCommand::DeleteModel { id, reply } => {
            let _ = reply.send(db.delete_model(&id).map_err(Into::into));
        }
        WorkerCommand::SaveSetting {
            key,
            value_json,
            reply,
        } => {
            let _ = reply.send(db.save_setting_raw(&key, &value_json).map_err(Into::into));
        }
        WorkerCommand::LoadSetting { key, reply } => {
            let _ = reply.send(db.load_setting_raw(&key).map_err(Into::into));
        }
        WorkerCommand::DeleteSetting { key, reply } => {
            let _ = reply.send(db.delete_setting(&key).map_err(Into::into));
        }
        WorkerCommand::ListSettings { reply } => {
            let _ = reply.send(db.list_settings().map_err(Into::into));
        }
        WorkerCommand::SchemaVersion { reply } => {
            let _ = reply.send(db.schema_version().map_err(Into::into));
        }
        other => handle_download_command(db, other),
    }
}

fn handle_download_command(db: &mut Database, cmd: WorkerCommand) {
    match cmd {
        WorkerCommand::UpsertDownload { job, reply } => {
            let _ = reply.send(db.upsert_download(&job).map_err(Into::into));
        }
        WorkerCommand::GetDownload { id, reply } => {
            let _ = reply.send(db.get_download(&id).map_err(Into::into));
        }
        WorkerCommand::ListDownloads { reply } => {
            let _ = reply.send(db.list_downloads().map_err(Into::into));
        }
        WorkerCommand::RecoverDownloads { reply } => {
            let _ = reply.send(db.recover_interrupted_downloads().map_err(Into::into));
        }
        WorkerCommand::DeleteDownload { id, reply } => {
            let _ = reply.send(db.delete_download(&id).map_err(Into::into));
        }
        WorkerCommand::SaveHfToken { token, reply } => {
            let _ = reply.send(db.save_hf_token(token.as_deref()).map_err(Into::into));
        }
        WorkerCommand::LoadHfToken { reply } => {
            let _ = reply.send(db.load_hf_token().map_err(Into::into));
        }
        WorkerCommand::SaveLlamaBinaryPath { path, reply } => {
            let _ = reply.send(
                db.save_llama_binary_path(path.as_deref())
                    .map_err(Into::into),
            );
        }
        WorkerCommand::LoadLlamaBinaryPath { reply } => {
            let _ = reply.send(db.load_llama_binary_path().map_err(Into::into));
        }
        _ => {}
    }
}
