use std::path::{Path, PathBuf};
use std::thread;

use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::{mpsc, oneshot};
use yali_core::{
    ChatMessage, Conversation, ConversationId, CoreError, DownloadId, DownloadJob, ModelDescriptor,
    StorageRepository,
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
                    let _ = init_tx.send(Err(err.into()));
                }
            })
            .map_err(StorageError::WorkerSpawn)?;

        init_rx.await.map_err(|_| CoreError::ChannelClosed)??;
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
            ));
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
        let value_json =
            serde_json::to_string(value).map_err(|e| CoreError::Serialization(e.to_string()))?;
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
        raw.map(|json| {
            serde_json::from_str(&json).map_err(|e| CoreError::Serialization(e.to_string()))
        })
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

    async fn send_async<T>(
        &self,
        build: impl FnOnce(oneshot::Sender<StorageResult<T>>) -> WorkerCommand,
    ) -> StorageResult<T> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(build(reply_tx))
            .await
            .map_err(|_| CoreError::ChannelClosed)?;
        reply_rx.await.map_err(|_| CoreError::ChannelClosed)?
    }

    fn send_sync<T: Send>(
        &self,
        build: impl FnOnce(oneshot::Sender<StorageResult<T>>) -> WorkerCommand,
    ) -> StorageResult<T> {
        let (reply_tx, reply_rx) = oneshot::channel();
        let cmd = build(reply_tx);
        let tx = self.tx.clone();
        let dispatch = move || -> StorageResult<T> {
            tx.blocking_send(cmd)
                .map_err(|_| CoreError::ChannelClosed)?;
            reply_rx
                .blocking_recv()
                .map_err(|_| CoreError::ChannelClosed)?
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
                scope
                    .spawn(dispatch)
                    .join()
                    .map_err(|_| CoreError::Storage("sync dispatch thread panicked".to_owned()))?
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
    }

    fn load_conversation(&self, id: &ConversationId) -> Result<Option<Conversation>, CoreError> {
        let id = id.clone();
        self.send_sync(|reply| WorkerCommand::LoadConversation { id, reply })
    }

    fn list_conversations(&self) -> Result<Vec<Conversation>, CoreError> {
        self.send_sync(|reply| WorkerCommand::ListConversations { reply })
    }

    fn delete_conversation(&self, id: &ConversationId) -> Result<(), CoreError> {
        let id = id.clone();
        self.send_sync(|reply| WorkerCommand::DeleteConversation { id, reply })
    }

    fn append_message(&self, message: &ChatMessage) -> Result<(), CoreError> {
        let message = message.clone();
        self.send_sync(|reply| WorkerCommand::AppendMessage { message, reply })
    }

    fn upsert_model(&self, model: &ModelDescriptor) -> Result<(), CoreError> {
        let model = model.clone();
        self.send_sync(|reply| WorkerCommand::UpsertModel { model, reply })
    }

    fn list_models(&self) -> Result<Vec<ModelDescriptor>, CoreError> {
        self.send_sync(|reply| WorkerCommand::ListModels { reply })
    }

    fn upsert_download(&self, job: &DownloadJob) -> Result<(), CoreError> {
        let job = Box::new(job.clone());
        self.send_sync(|reply| WorkerCommand::UpsertDownload { job, reply })
    }

    fn get_download(&self, id: &DownloadId) -> Result<Option<DownloadJob>, CoreError> {
        let id = id.clone();
        self.send_sync(|reply| WorkerCommand::GetDownload { id, reply })
    }

    fn list_downloads(&self) -> Result<Vec<DownloadJob>, CoreError> {
        self.send_sync(|reply| WorkerCommand::ListDownloads { reply })
    }

    fn delete_download(&self, id: &DownloadId) -> Result<(), CoreError> {
        let id = id.clone();
        self.send_sync(|reply| WorkerCommand::DeleteDownload { id, reply })
    }

    fn save_hf_token(&self, token: Option<&str>) -> Result<(), CoreError> {
        let token = token.map(str::to_owned);
        self.send_sync(|reply| WorkerCommand::SaveHfToken { token, reply })
    }

    fn load_hf_token(&self) -> Result<Option<String>, CoreError> {
        self.send_sync(|reply| WorkerCommand::LoadHfToken { reply })
    }

    fn save_llama_binary_path(&self, path: Option<&str>) -> Result<(), CoreError> {
        let path = path.map(str::to_owned);
        self.send_sync(|reply| WorkerCommand::SaveLlamaBinaryPath { path, reply })
    }

    fn load_llama_binary_path(&self) -> Result<Option<String>, CoreError> {
        self.send_sync(|reply| WorkerCommand::LoadLlamaBinaryPath { reply })
    }
}
