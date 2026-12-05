use std::collections::HashMap;
use std::sync::Mutex;

use yali_core::{
    ChatMessage, Conversation, ConversationId, CoreError, DownloadId, DownloadJob, ModelDescriptor,
    StorageRepository, ThemeMode,
};

#[derive(Default)]
pub(crate) struct MemoryStorage {
    models: Mutex<HashMap<String, ModelDescriptor>>,
    downloads: Mutex<HashMap<DownloadId, DownloadJob>>,
    hf_token: Mutex<Option<String>>,
    llama_binary_path: Mutex<Option<String>>,
    theme_mode: Mutex<ThemeMode>,
}

impl StorageRepository for MemoryStorage {
    fn save_conversation(&self, _conversation: &Conversation) -> Result<(), CoreError> {
        Ok(())
    }

    fn load_conversation(&self, _id: &ConversationId) -> Result<Option<Conversation>, CoreError> {
        Ok(None)
    }

    fn list_conversations(&self) -> Result<Vec<Conversation>, CoreError> {
        Ok(Vec::new())
    }

    fn delete_conversation(&self, _id: &ConversationId) -> Result<(), CoreError> {
        Ok(())
    }

    fn append_message(&self, _message: &ChatMessage) -> Result<(), CoreError> {
        Ok(())
    }

    fn upsert_model(&self, model: &ModelDescriptor) -> Result<(), CoreError> {
        model.validate()?;
        let mut g = self.models.lock().unwrap_or_else(|p| p.into_inner());
        g.insert(model.id.clone(), model.clone());
        Ok(())
    }

    fn list_models(&self) -> Result<Vec<ModelDescriptor>, CoreError> {
        let g = self.models.lock().unwrap_or_else(|p| p.into_inner());
        Ok(g.values().cloned().collect())
    }

    fn upsert_download(&self, job: &DownloadJob) -> Result<(), CoreError> {
        job.validate()?;
        let mut g = self.downloads.lock().unwrap_or_else(|p| p.into_inner());
        g.insert(job.id.clone(), job.clone());
        Ok(())
    }

    fn get_download(&self, id: &DownloadId) -> Result<Option<DownloadJob>, CoreError> {
        let g = self.downloads.lock().unwrap_or_else(|p| p.into_inner());
        Ok(g.get(id).cloned())
    }

    fn list_downloads(&self) -> Result<Vec<DownloadJob>, CoreError> {
        let g = self.downloads.lock().unwrap_or_else(|p| p.into_inner());
        Ok(g.values().cloned().collect())
    }

    fn delete_download(&self, id: &DownloadId) -> Result<(), CoreError> {
        let mut g = self.downloads.lock().unwrap_or_else(|p| p.into_inner());
        g.remove(id);
        Ok(())
    }

    fn save_hf_token(&self, token: Option<&str>) -> Result<(), CoreError> {
        let mut g = self.hf_token.lock().unwrap_or_else(|p| p.into_inner());
        *g = token
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        Ok(())
    }

    fn load_hf_token(&self) -> Result<Option<String>, CoreError> {
        let g = self.hf_token.lock().unwrap_or_else(|p| p.into_inner());
        Ok(g.clone())
    }

    fn save_llama_binary_path(&self, path: Option<&str>) -> Result<(), CoreError> {
        let mut g = self
            .llama_binary_path
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        *g = path
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        Ok(())
    }

    fn load_llama_binary_path(&self) -> Result<Option<String>, CoreError> {
        let g = self
            .llama_binary_path
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        Ok(g.clone())
    }

    fn save_theme_mode(&self, mode: ThemeMode) -> Result<(), CoreError> {
        let mut g = self.theme_mode.lock().unwrap_or_else(|p| p.into_inner());
        *g = mode;
        Ok(())
    }

    fn load_theme_mode(&self) -> Result<ThemeMode, CoreError> {
        let g = self.theme_mode.lock().unwrap_or_else(|p| p.into_inner());
        Ok(*g)
    }
}
