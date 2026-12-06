use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{OptionalExtension, Row, params};
use yali_core::{CoreError, DownloadId, DownloadJob, DownloadState, QuantFile, ThemeMode};

use crate::db::Database;
use crate::error::StorageError;
use crate::rows::{invalid_col, to_from_sql_err};

pub const HF_TOKEN_SETTING_KEY: &str = "hub.hf_token";
pub const LLAMA_BINARY_SETTING_KEY: &str = "engine.llama_binary_path";
pub const THEME_MODE_SETTING_KEY: &str = "ui.theme_mode";

impl Database {
    pub fn upsert_download(&mut self, job: &DownloadJob) -> Result<(), StorageError> {
        job.validate()?;
        let target_dir = job.target_dir.to_str().ok_or_else(|| {
            CoreError::Validation("download target_dir must be valid utf-8".to_owned())
        })?;
        let files_json = serde_json::to_string(&job.files)?;
        let downloaded = i64::try_from(job.downloaded_bytes)
            .map_err(|_| CoreError::Validation("downloaded_bytes overflow".to_owned()))?;
        let total = i64::try_from(job.total_bytes)
            .map_err(|_| CoreError::Validation("total_bytes overflow".to_owned()))?;
        let speed = i64::try_from(job.speed_bps)
            .map_err(|_| CoreError::Validation("speed_bps overflow".to_owned()))?;
        let eta = job
            .eta_secs
            .map(|secs| {
                i64::try_from(secs)
                    .map_err(|_| CoreError::Validation("eta_secs overflow".to_owned()))
            })
            .transpose()?;

        self.conn.execute(
            "INSERT INTO downloads (
                id, repo_id, quant_label, target_dir, files_json,
                downloaded_bytes, total_bytes, speed_bps, eta_secs,
                state, error, supports_reasoning, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(id) DO UPDATE SET
                repo_id = excluded.repo_id,
                quant_label = excluded.quant_label,
                target_dir = excluded.target_dir,
                files_json = excluded.files_json,
                downloaded_bytes = excluded.downloaded_bytes,
                total_bytes = excluded.total_bytes,
                speed_bps = excluded.speed_bps,
                eta_secs = excluded.eta_secs,
                state = excluded.state,
                error = excluded.error,
                supports_reasoning = excluded.supports_reasoning,
                created_at = excluded.created_at,
                updated_at = excluded.updated_at",
            params![
                job.id.as_str(),
                job.repo_id,
                job.quant_label,
                target_dir,
                files_json,
                downloaded,
                total,
                speed,
                eta,
                job.state.as_str(),
                job.error,
                i64::from(job.supports_reasoning),
                job.created_at_unix_ms,
                job.updated_at_unix_ms,
            ],
        )?;
        Ok(())
    }

    pub fn get_download(&self, id: &DownloadId) -> Result<Option<DownloadJob>, StorageError> {
        self.conn
            .query_row(
                "SELECT id, repo_id, quant_label, target_dir, files_json,
                        downloaded_bytes, total_bytes, speed_bps, eta_secs,
                        state, error, supports_reasoning, created_at, updated_at
                 FROM downloads
                 WHERE id = ?1",
                params![id.as_str()],
                map_download_row,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_downloads(&self) -> Result<Vec<DownloadJob>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, repo_id, quant_label, target_dir, files_json,
                    downloaded_bytes, total_bytes, speed_bps, eta_secs,
                    state, error, supports_reasoning, created_at, updated_at
             FROM downloads
             ORDER BY created_at DESC, id ASC",
        )?;
        let rows = stmt.query_map([], map_download_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn recover_interrupted_downloads(&mut self) -> Result<Vec<DownloadJob>, StorageError> {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0_i64, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        self.conn.execute(
            "UPDATE downloads
             SET state = CASE
                     WHEN state IN ('queued', 'downloading', 'verifying') THEN 'paused'
                     ELSE state
                 END,
                 speed_bps = 0,
                 eta_secs = NULL,
                 updated_at = MAX(updated_at, ?1)
             WHERE state IN ('queued', 'downloading', 'paused', 'verifying')",
            params![now_ms],
        )?;
        self.list_downloads()
    }

    pub fn delete_download(&mut self, id: &DownloadId) -> Result<(), StorageError> {
        self.conn
            .execute("DELETE FROM downloads WHERE id = ?1", params![id.as_str()])?;
        Ok(())
    }

    pub fn save_hf_token(&mut self, token: Option<&str>) -> Result<(), StorageError> {
        match token.map(str::trim).filter(|t| !t.is_empty()) {
            Some(clean) => self.save_setting(HF_TOKEN_SETTING_KEY, &clean),
            None => self.delete_setting(HF_TOKEN_SETTING_KEY),
        }
    }

    pub fn load_hf_token(&self) -> Result<Option<String>, StorageError> {
        let loaded: Option<String> = self.load_setting(HF_TOKEN_SETTING_KEY)?;
        Ok(loaded
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()))
    }

    pub fn save_llama_binary_path(&mut self, path: Option<&str>) -> Result<(), StorageError> {
        match path.map(str::trim).filter(|p| !p.is_empty()) {
            Some(clean) => self.save_setting(LLAMA_BINARY_SETTING_KEY, &clean),
            None => self.delete_setting(LLAMA_BINARY_SETTING_KEY),
        }
    }

    pub fn load_llama_binary_path(&self) -> Result<Option<String>, StorageError> {
        let loaded: Option<String> = self.load_setting(LLAMA_BINARY_SETTING_KEY)?;
        Ok(loaded
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()))
    }

    pub fn save_theme_mode(&mut self, mode: ThemeMode) -> Result<(), StorageError> {
        self.save_setting(THEME_MODE_SETTING_KEY, &mode)
    }

    pub fn load_theme_mode(&self) -> Result<ThemeMode, StorageError> {
        Ok(self
            .load_setting::<ThemeMode>(THEME_MODE_SETTING_KEY)?
            .unwrap_or_default())
    }
}

fn map_download_row(row: &Row<'_>) -> rusqlite::Result<DownloadJob> {
    let raw_id: String = row.get(0)?;
    let id = DownloadId::new(raw_id).map_err(to_from_sql_err)?;
    let files_raw: String = row.get(4)?;
    let files: Vec<QuantFile> = serde_json::from_str(&files_raw).map_err(to_from_sql_err)?;
    let downloaded_i64: i64 = row.get(5)?;
    let total_i64: i64 = row.get(6)?;
    let speed_i64: i64 = row.get(7)?;
    let eta_i64: Option<i64> = row.get(8)?;
    let state_raw: String = row.get(9)?;
    let state = DownloadState::from_db_str(&state_raw).map_err(|_| invalid_col("state"))?;
    let supports_reasoning_raw: i64 = row.get(11)?;

    let downloaded_bytes =
        u64::try_from(downloaded_i64).map_err(|_| invalid_col("downloaded_bytes"))?;
    let total_bytes = u64::try_from(total_i64).map_err(|_| invalid_col("total_bytes"))?;
    let speed_bps = u64::try_from(speed_i64).map_err(|_| invalid_col("speed_bps"))?;
    let eta_secs = eta_i64
        .map(|val| u64::try_from(val).map_err(|_| invalid_col("eta_secs")))
        .transpose()?;
    let target_dir_str: String = row.get(3)?;

    let job = DownloadJob {
        id,
        repo_id: row.get(1)?,
        quant_label: row.get(2)?,
        target_dir: PathBuf::from(target_dir_str),
        files,
        downloaded_bytes,
        total_bytes,
        speed_bps,
        eta_secs,
        state,
        error: row.get(10)?,
        supports_reasoning: supports_reasoning_raw != 0,
        created_at_unix_ms: row.get(12)?,
        updated_at_unix_ms: row.get(13)?,
    };
    job.validate().map_err(to_from_sql_err)?;
    Ok(job)
}
