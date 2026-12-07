use std::path::{Path, PathBuf};
use std::thread;

use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::{mpsc, oneshot};
use yali_core::{
    ChatMessage, Conversation, ConversationId, CoreError, DownloadId, DownloadJob, ModelDescriptor,
    StorageRepository, ThemeMode,
};

use crate::StorageResult;
use crate::db::Database;
use crate::error::StorageError;
use crate::worker::{WorkerCommand, handle_command};

const DEFAULT_CHANNEL_CAPACITY: usize = 256;

#[derive(Debug, Clone)]
pub struct SqliteRepository {
    tx: mpsc::Sender<WorkerCommand>,
}

impl SqliteRepository {
    pub async fn connect(path: impl Into<PathBuf>) -> StorageResult<Self> {
        let path = path.into();
        let (tx, mut rx) = mpsc::channel(DEFAULT_CHANNEL_CAPACITY);
        let (init_tx, init_rx) = oneshot::channel::<StorageResult<()>>();

        thread::Builder::new()
            .name("yali-sqlite-worker".to_owned())
            .spawn(move || match Database::open(&path) {
                Ok(mut db) => {
                    let _ = init_tx.send(Ok(()));
                    while let Some(cmd) = rx.blocking_recv() {
                        handle_command(&mut db, cmd);
                    }
                }
                Err(err) => {
                    let _ = init_tx.send(Err(err));
                }
            })
            .map_err(StorageError::WorkerSpawn)?;

        init_rx.await.map_err(|_| StorageError::ChannelClosed)??;
        Ok(Self { tx })
    }

    pub fn open(path: impl AsRef<Path>) -> StorageResult<Self> {
        let db = Database::open(path)?;
        Self::with_capacity(db, DEFAULT_CHANNEL_CAPACITY)
    }

    pub fn open_in_memory() -> StorageResult<Self> {
        let db = Database::open_in_memory()?;
        Self::with_capacity(db, DEFAULT_CHANNEL_CAPACITY)
    }

    pub fn with_capacity(mut db: Database, capacity: usize) -> StorageResult<Self> {
        if capacity == 0 {
            return Err(CoreError::Validation(
                "repository channel capacity must be greater than zero".to_owned(),
            )
            .into());
        }
        let (tx, mut rx) = mpsc::channel(capacity);
        thread::Builder::new()
            .name("yali-sqlite-worker".to_owned())
            .spawn(move || {
                while let Some(cmd) = rx.blocking_recv() {
                    handle_command(&mut db, cmd);
                }
            })
            .map_err(StorageError::WorkerSpawn)?;
        Ok(Self { tx })
    }

    pub async fn schema_version(&self) -> StorageResult<u32> {
        self.send_async(|reply| WorkerCommand::SchemaVersion { reply })
            .await
    }

    pub async fn save_conversation(&self, conversation: &Conversation) -> StorageResult<()> {
        let conversation = conversation.clone();
        self.send_async(|reply| WorkerCommand::SaveConversation {
            conversation,
            reply,
        })
        .await
    }

    pub async fn load_conversation(
        &self,
        id: &ConversationId,
    ) -> StorageResult<Option<Conversation>> {
        let id = id.clone();
        self.send_async(|reply| WorkerCommand::LoadConversation { id, reply })
            .await
    }

    pub async fn list_conversations(&self) -> StorageResult<Vec<Conversation>> {
        self.send_async(|reply| WorkerCommand::ListConversations { reply })
            .await
    }

    pub async fn delete_conversation(&self, id: &ConversationId) -> StorageResult<()> {
        let id = id.clone();
        self.send_async(|reply| WorkerCommand::DeleteConversation { id, reply })
            .await
    }

    pub async fn append_message(&self, message: &ChatMessage) -> StorageResult<()> {
        let message = message.clone();
        self.send_async(|reply| WorkerCommand::AppendMessage { message, reply })
            .await
    }

    pub async fn count_messages(&self) -> StorageResult<u64> {
        self.send_async(|reply| WorkerCommand::CountMessages { reply })
            .await
    }

    pub async fn search_conversations(&self, query: &str) -> StorageResult<Vec<Conversation>> {
        let query = query.to_owned();
        self.send_async(|reply| WorkerCommand::SearchConversations { query, reply })
            .await
    }

    pub async fn upsert_model(&self, model: &ModelDescriptor) -> StorageResult<()> {
        let model = model.clone();
        self.send_async(|reply| WorkerCommand::UpsertModel { model, reply })
            .await
    }

    pub async fn get_model(&self, id: &str) -> StorageResult<Option<ModelDescriptor>> {
        let id = id.to_owned();
        self.send_async(|reply| WorkerCommand::GetModel { id, reply })
            .await
    }

    pub async fn list_models(&self) -> StorageResult<Vec<ModelDescriptor>> {
        self.send_async(|reply| WorkerCommand::ListModels { reply })
            .await
    }

    pub async fn delete_model(&self, id: &str) -> StorageResult<()> {
        let id = id.to_owned();
        self.send_async(|reply| WorkerCommand::DeleteModel { id, reply })
            .await
    }

    pub async fn save_setting<T: Serialize>(&self, key: &str, value: &T) -> StorageResult<()> {
        let key = key.to_owned();
        let value_json = serde_json::to_string(value)?;
        self.send_async(|reply| WorkerCommand::SaveSetting {
            key,
            value_json,
            reply,
        })
        .await
    }

    pub async fn load_setting<T: DeserializeOwned>(&self, key: &str) -> StorageResult<Option<T>> {
        let key = key.to_owned();
        let raw = self
            .send_async(|reply| WorkerCommand::LoadSetting { key, reply })
            .await?;
        raw.map(|json| serde_json::from_str(&json).map_err(StorageError::from))
            .transpose()
    }

    pub async fn delete_setting(&self, key: &str) -> StorageResult<()> {
        let key = key.to_owned();
        self.send_async(|reply| WorkerCommand::DeleteSetting { key, reply })
            .await
    }

    pub async fn list_settings(&self) -> StorageResult<Vec<(String, serde_json::Value)>> {
        self.send_async(|reply| WorkerCommand::ListSettings { reply })
            .await
    }

    pub(crate) async fn send_async<T>(
        &self,
        build: impl FnOnce(oneshot::Sender<StorageResult<T>>) -> WorkerCommand,
    ) -> StorageResult<T> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(build(reply_tx))
            .await
            .map_err(|_| StorageError::ChannelClosed)?;
        reply_rx.await.map_err(|_| StorageError::ChannelClosed)?
    }

    pub(crate) fn send_sync<T: Send>(
        &self,
        build: impl FnOnce(oneshot::Sender<StorageResult<T>>) -> WorkerCommand,
    ) -> StorageResult<T> {
        let (reply_tx, reply_rx) = oneshot::channel();
        let cmd = build(reply_tx);
        let tx = self.tx.clone();
        let dispatch = move || -> StorageResult<T> {
            tx.blocking_send(cmd)
                .map_err(|_| StorageError::ChannelClosed)?;
            reply_rx
                .blocking_recv()
                .map_err(|_| StorageError::ChannelClosed)?
        };

        // Tokio panics if `blocking_send`/`blocking_recv` is invoked directly on an async
        // runtime thread without `block_in_place` (multi-thread) or an isolated OS thread
        // (current-thread), while the SQLite worker runs on its own OS thread and never deadlocks.
        match tokio::runtime::Handle::try_current() {
            Err(_) => dispatch(),
            Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
                tokio::task::block_in_place(dispatch)
            }
            Ok(_) => thread::scope(|scope| {
                scope.spawn(dispatch).join().map_err(|_| {
                    StorageError::Core(CoreError::Storage(
                        "sync dispatch thread panicked".to_owned(),
                    ))
                })?
            }),
        }
    }
}

impl StorageRepository for SqliteRepository {
    fn save_conversation(&self, conversation: &Conversation) -> Result<(), CoreError> {
        let conversation = conversation.clone();
        self.send_sync(|reply| WorkerCommand::SaveConversation {
            conversation,
            reply,
        })
        .map_err(Into::into)
    }

    fn load_conversation(&self, id: &ConversationId) -> Result<Option<Conversation>, CoreError> {
        let id = id.clone();
        self.send_sync(|reply| WorkerCommand::LoadConversation { id, reply })
            .map_err(Into::into)
    }

    fn list_conversations(&self) -> Result<Vec<Conversation>, CoreError> {
        self.send_sync(|reply| WorkerCommand::ListConversations { reply })
            .map_err(Into::into)
    }

    fn delete_conversation(&self, id: &ConversationId) -> Result<(), CoreError> {
        let id = id.clone();
        self.send_sync(|reply| WorkerCommand::DeleteConversation { id, reply })
            .map_err(Into::into)
    }

    fn append_message(&self, message: &ChatMessage) -> Result<(), CoreError> {
        let message = message.clone();
        self.send_sync(|reply| WorkerCommand::AppendMessage { message, reply })
            .map_err(Into::into)
    }

    fn upsert_model(&self, model: &ModelDescriptor) -> Result<(), CoreError> {
        let model = model.clone();
        self.send_sync(|reply| WorkerCommand::UpsertModel { model, reply })
            .map_err(Into::into)
    }

    fn list_models(&self) -> Result<Vec<ModelDescriptor>, CoreError> {
        self.send_sync(|reply| WorkerCommand::ListModels { reply })
            .map_err(Into::into)
    }

    fn upsert_download(&self, job: &DownloadJob) -> Result<(), CoreError> {
        let job = Box::new(job.clone());
        self.send_sync(|reply| WorkerCommand::UpsertDownload { job, reply })
            .map_err(Into::into)
    }

    fn get_download(&self, id: &DownloadId) -> Result<Option<DownloadJob>, CoreError> {
        let id = id.clone();
        self.send_sync(|reply| WorkerCommand::GetDownload { id, reply })
            .map_err(Into::into)
    }

    fn list_downloads(&self) -> Result<Vec<DownloadJob>, CoreError> {
        self.send_sync(|reply| WorkerCommand::ListDownloads { reply })
            .map_err(Into::into)
    }

    fn delete_download(&self, id: &DownloadId) -> Result<(), CoreError> {
        let id = id.clone();
        self.send_sync(|reply| WorkerCommand::DeleteDownload { id, reply })
            .map_err(Into::into)
    }

    fn save_hf_token(&self, token: Option<&str>) -> Result<(), CoreError> {
        let token = token.map(str::to_owned);
        self.send_sync(|reply| WorkerCommand::SaveHfToken { token, reply })
            .map_err(Into::into)
    }

    fn load_hf_token(&self) -> Result<Option<String>, CoreError> {
        self.send_sync(|reply| WorkerCommand::LoadHfToken { reply })
            .map_err(Into::into)
    }

    fn save_llama_binary_path(&self, path: Option<&str>) -> Result<(), CoreError> {
        let path = path.map(str::to_owned);
        self.send_sync(|reply| WorkerCommand::SaveLlamaBinaryPath { path, reply })
            .map_err(Into::into)
    }

    fn load_llama_binary_path(&self) -> Result<Option<String>, CoreError> {
        self.send_sync(|reply| WorkerCommand::LoadLlamaBinaryPath { reply })
            .map_err(Into::into)
    }

    fn save_theme_mode(&self, mode: ThemeMode) -> Result<(), CoreError> {
        self.send_sync(|reply| WorkerCommand::SaveThemeMode { mode, reply })
            .map_err(Into::into)
    }

    fn load_theme_mode(&self) -> Result<ThemeMode, CoreError> {
        self.send_sync(|reply| WorkerCommand::LoadThemeMode { reply })
            .map_err(Into::into)
    }

    fn save_auto_load_last_model(&self, enabled: bool) -> Result<(), CoreError> {
        self.send_sync(|reply| WorkerCommand::SaveAutoLoadLastModel { enabled, reply })
            .map_err(Into::into)
    }

    fn load_auto_load_last_model(&self) -> Result<bool, CoreError> {
        self.send_sync(|reply| WorkerCommand::LoadAutoLoadLastModel { reply })
            .map_err(Into::into)
    }

    fn save_eject_model_on_exit(&self, enabled: bool) -> Result<(), CoreError> {
        self.send_sync(|reply| WorkerCommand::SaveEjectModelOnExit { enabled, reply })
            .map_err(Into::into)
    }

    fn load_eject_model_on_exit(&self) -> Result<bool, CoreError> {
        self.send_sync(|reply| WorkerCommand::LoadEjectModelOnExit { reply })
            .map_err(Into::into)
    }

    fn save_last_used_model_id(&self, model_id: Option<&str>) -> Result<(), CoreError> {
        let model_id = model_id.map(str::to_owned);
        self.send_sync(|reply| WorkerCommand::SaveLastUsedModelId { model_id, reply })
            .map_err(Into::into)
    }

    fn load_last_used_model_id(&self) -> Result<Option<String>, CoreError> {
        self.send_sync(|reply| WorkerCommand::LoadLastUsedModelId { reply })
            .map_err(Into::into)
    }
}
