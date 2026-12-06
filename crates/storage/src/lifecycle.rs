use crate::db::Database;
use crate::error::StorageError;

pub const AUTO_LOAD_LAST_MODEL_SETTING_KEY: &str = "runtime.auto_load_last_model";
pub const EJECT_MODEL_ON_EXIT_SETTING_KEY: &str = "runtime.eject_model_on_exit";
pub const LAST_USED_MODEL_ID_SETTING_KEY: &str = "runtime.last_used_model_id";

impl Database {
    pub fn save_auto_load_last_model(&mut self, enabled: bool) -> Result<(), StorageError> {
        self.save_setting(AUTO_LOAD_LAST_MODEL_SETTING_KEY, &enabled)
    }

    pub fn load_auto_load_last_model(&self) -> Result<bool, StorageError> {
        Ok(self
            .load_setting::<bool>(AUTO_LOAD_LAST_MODEL_SETTING_KEY)?
            .unwrap_or(false))
    }

    pub fn save_eject_model_on_exit(&mut self, enabled: bool) -> Result<(), StorageError> {
        self.save_setting(EJECT_MODEL_ON_EXIT_SETTING_KEY, &enabled)
    }

    pub fn load_eject_model_on_exit(&self) -> Result<bool, StorageError> {
        Ok(self
            .load_setting::<bool>(EJECT_MODEL_ON_EXIT_SETTING_KEY)?
            .unwrap_or(true))
    }

    pub fn save_last_used_model_id(&mut self, model_id: Option<&str>) -> Result<(), StorageError> {
        match model_id.map(str::trim).filter(|id| !id.is_empty()) {
            Some(clean) => self.save_setting(LAST_USED_MODEL_ID_SETTING_KEY, &clean),
            None => self.delete_setting(LAST_USED_MODEL_ID_SETTING_KEY),
        }
    }

    pub fn load_last_used_model_id(&self) -> Result<Option<String>, StorageError> {
        let loaded: Option<String> = self.load_setting(LAST_USED_MODEL_ID_SETTING_KEY)?;
        Ok(loaded
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()))
    }
}
