use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use yali_core::{BackendKind, CoreError, GgufMetadata, ModelDescriptor};

use crate::db::Database;
use crate::error::StorageError;
use crate::rows::{invalid_col, to_from_sql_err};

impl Database {
    pub fn upsert_model(&mut self, model: &ModelDescriptor) -> Result<(), StorageError> {
        model.validate()?;
        let gguf_json = model.gguf.as_ref().map(serde_json::to_string).transpose()?;
        let (gguf_path, remote_endpoint) = match model.backend {
            BackendKind::LlamaServerLocal => (Some(model.location.as_str()), None),
            BackendKind::Ollama | BackendKind::OpenAiCompatible => {
                (None, Some(model.location.as_str()))
            }
        };

        self.conn.execute(
            "INSERT INTO models (
                id, display_name, backend, location,
                gguf_path, gguf_metadata_json, remote_endpoint,
                mmproj_path, supports_reasoning, supports_vision
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                display_name = excluded.display_name,
                backend = excluded.backend,
                location = excluded.location,
                gguf_path = excluded.gguf_path,
                gguf_metadata_json = excluded.gguf_metadata_json,
                remote_endpoint = excluded.remote_endpoint,
                mmproj_path = excluded.mmproj_path,
                supports_reasoning = excluded.supports_reasoning,
                supports_vision = excluded.supports_vision",
            params![
                model.id,
                model.display_name,
                model.backend.to_string(),
                model.location,
                gguf_path,
                gguf_json,
                remote_endpoint,
                model.mmproj_path,
                i64::from(model.supports_reasoning),
                i64::from(model.supports_vision),
            ],
        )?;
        Ok(())
    }

    pub fn get_model(&self, id: &str) -> Result<Option<ModelDescriptor>, StorageError> {
        if id.trim().is_empty() {
            return Err(CoreError::Validation("model id must not be empty".to_owned()).into());
        }
        self.conn
            .query_row(
                "SELECT id, display_name, backend, location, gguf_metadata_json,
                        mmproj_path, supports_reasoning, supports_vision
                 FROM models
                 WHERE id = ?1",
                params![id],
                map_model_row,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_models(&self) -> Result<Vec<ModelDescriptor>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, display_name, backend, location, gguf_metadata_json,
                    mmproj_path, supports_reasoning, supports_vision
             FROM models
             ORDER BY display_name ASC, id ASC",
        )?;
        let rows = stmt.query_map([], map_model_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn delete_model(&mut self, id: &str) -> Result<(), StorageError> {
        if id.trim().is_empty() {
            return Err(CoreError::Validation("model id must not be empty".to_owned()).into());
        }
        self.conn
            .execute("DELETE FROM models WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn save_setting<T: Serialize>(&mut self, key: &str, value: &T) -> Result<(), StorageError> {
        let raw = serde_json::to_string(value)?;
        self.save_setting_raw(key, &raw)
    }

    pub fn load_setting<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, StorageError> {
        match self.load_setting_raw(key)? {
            Some(raw) => Ok(Some(serde_json::from_str(&raw)?)),
            None => Ok(None),
        }
    }

    pub fn save_setting_raw(&mut self, key: &str, value_json: &str) -> Result<(), StorageError> {
        if key.trim().is_empty() {
            return Err(CoreError::Validation("setting key must not be empty".to_owned()).into());
        }
        let _: serde_json::Value = serde_json::from_str(value_json)?;
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0_i64, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));

        self.conn.execute(
            "INSERT INTO settings (key, value_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET
                value_json = excluded.value_json,
                updated_at = excluded.updated_at",
            params![key, value_json, now_ms],
        )?;
        Ok(())
    }

    pub fn load_setting_raw(&self, key: &str) -> Result<Option<String>, StorageError> {
        if key.trim().is_empty() {
            return Err(CoreError::Validation("setting key must not be empty".to_owned()).into());
        }
        self.conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn delete_setting(&mut self, key: &str) -> Result<(), StorageError> {
        if key.trim().is_empty() {
            return Err(CoreError::Validation("setting key must not be empty".to_owned()).into());
        }
        self.conn
            .execute("DELETE FROM settings WHERE key = ?1", params![key])?;
        Ok(())
    }

    pub fn list_settings(&self) -> Result<Vec<(String, serde_json::Value)>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT key, value_json FROM settings ORDER BY key ASC")?;
        let rows = stmt.query_map([], |row| {
            let key: String = row.get(0)?;
            let raw: String = row.get(1)?;
            let value: serde_json::Value = serde_json::from_str(&raw).map_err(to_from_sql_err)?;
            Ok((key, value))
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }
}

fn map_model_row(row: &Row<'_>) -> rusqlite::Result<ModelDescriptor> {
    let backend_str: String = row.get(2)?;
    let backend = match backend_str.as_str() {
        "llama_server_local" => BackendKind::LlamaServerLocal,
        "ollama" => BackendKind::Ollama,
        "openai_compatible" => BackendKind::OpenAiCompatible,
        _ => return Err(invalid_col("backend")),
    };
    let gguf_raw: Option<String> = row.get(4)?;
    let gguf: Option<GgufMetadata> = gguf_raw
        .map(|raw| serde_json::from_str(&raw).map_err(to_from_sql_err))
        .transpose()?;
    let mmproj_path: Option<String> = row.get(5)?;
    let supports_reasoning_raw: i64 = row.get(6)?;
    let supports_vision_raw: i64 = row.get(7)?;

    let model = ModelDescriptor {
        id: row.get(0)?,
        display_name: row.get(1)?,
        backend,
        location: row.get(3)?,
        gguf,
        mmproj_path,
        supports_reasoning: supports_reasoning_raw != 0,
        supports_vision: supports_vision_raw != 0,
    };
    model.validate().map_err(to_from_sql_err)?;
    Ok(model)
}
