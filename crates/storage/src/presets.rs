use rusqlite::{OptionalExtension, Row, params};
use yali_core::{CoreError, SamplingProfile, SystemPromptPreset};

use crate::db::Database;
use crate::error::StorageError;
use crate::rows::{invalid_col, to_from_sql_err};

impl Database {
    pub fn upsert_prompt_preset(
        &mut self,
        preset: &SystemPromptPreset,
    ) -> Result<(), StorageError> {
        preset.validate()?;
        self.conn.execute(
            "INSERT INTO system_prompt_presets (id, name, content, is_builtin, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                content = excluded.content,
                is_builtin = excluded.is_builtin,
                updated_at = excluded.updated_at",
            params![
                preset.id,
                preset.name,
                preset.content,
                i64::from(preset.is_builtin),
                preset.updated_at_unix_ms,
            ],
        )?;
        Ok(())
    }

    pub fn list_prompt_presets(&self) -> Result<Vec<SystemPromptPreset>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, content, is_builtin, updated_at
             FROM system_prompt_presets
             ORDER BY is_builtin DESC, name ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let builtin_raw: i64 = row.get(3)?;
            let preset = SystemPromptPreset {
                id: row.get(0)?,
                name: row.get(1)?,
                content: row.get(2)?,
                is_builtin: builtin_raw != 0,
                updated_at_unix_ms: row.get(4)?,
            };
            preset.validate().map_err(to_from_sql_err)?;
            Ok(preset)
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn delete_prompt_preset(&mut self, id: &str) -> Result<(), StorageError> {
        if id.trim().is_empty() {
            return Err(CoreError::Validation("preset id must not be empty".to_owned()).into());
        }
        let is_builtin: Option<i64> = self
            .conn
            .query_row(
                "SELECT is_builtin FROM system_prompt_presets WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()?;
        if is_builtin == Some(1) {
            return Err(CoreError::Validation(
                "built-in system prompt presets cannot be deleted".to_owned(),
            )
            .into());
        }
        self.conn.execute(
            "DELETE FROM system_prompt_presets WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn upsert_sampling_profile(
        &mut self,
        profile: &SamplingProfile,
    ) -> Result<(), StorageError> {
        profile.validate()?;
        self.conn.execute(
            "INSERT INTO sampling_profiles (
                id, name, temperature, top_p, min_p, repeat_penalty,
                max_tokens, ctx_size, seed, is_builtin, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                temperature = excluded.temperature,
                top_p = excluded.top_p,
                min_p = excluded.min_p,
                repeat_penalty = excluded.repeat_penalty,
                max_tokens = excluded.max_tokens,
                ctx_size = excluded.ctx_size,
                seed = excluded.seed,
                is_builtin = excluded.is_builtin,
                updated_at = excluded.updated_at",
            params![
                profile.id,
                profile.name,
                profile.temperature,
                profile.top_p,
                profile.min_p,
                profile.repeat_penalty,
                profile.max_tokens.map(i64::from),
                i64::from(profile.ctx_size),
                profile.seed,
                i64::from(profile.is_builtin),
                profile.updated_at_unix_ms,
            ],
        )?;
        Ok(())
    }

    pub fn list_sampling_profiles(&self) -> Result<Vec<SamplingProfile>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, temperature, top_p, min_p, repeat_penalty,
                    max_tokens, ctx_size, seed, is_builtin, updated_at
             FROM sampling_profiles
             ORDER BY is_builtin DESC, name ASC, id ASC",
        )?;
        let rows = stmt.query_map([], map_sampling_profile_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn delete_sampling_profile(&mut self, id: &str) -> Result<(), StorageError> {
        if id.trim().is_empty() {
            return Err(
                CoreError::Validation("sampling profile id must not be empty".to_owned()).into(),
            );
        }
        let is_builtin: Option<i64> = self
            .conn
            .query_row(
                "SELECT is_builtin FROM sampling_profiles WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()?;
        if is_builtin == Some(1) {
            return Err(CoreError::Validation(
                "built-in sampling profiles cannot be deleted".to_owned(),
            )
            .into());
        }
        self.conn
            .execute("DELETE FROM sampling_profiles WHERE id = ?1", params![id])?;
        Ok(())
    }
}

fn map_sampling_profile_row(row: &Row<'_>) -> rusqlite::Result<SamplingProfile> {
    let max_tokens_raw: Option<i64> = row.get(6)?;
    let max_tokens = max_tokens_raw
        .map(|v| u32::try_from(v).map_err(|_| invalid_col("max_tokens")))
        .transpose()?;
    let ctx_raw: i64 = row.get(7)?;
    let ctx_size = u32::try_from(ctx_raw).map_err(|_| invalid_col("ctx_size"))?;
    let builtin_raw: i64 = row.get(9)?;
    let profile = SamplingProfile {
        id: row.get(0)?,
        name: row.get(1)?,
        temperature: row.get(2)?,
        top_p: row.get(3)?,
        min_p: row.get(4)?,
        repeat_penalty: row.get(5)?,
        max_tokens,
        ctx_size,
        seed: row.get(8)?,
        is_builtin: builtin_raw != 0,
        updated_at_unix_ms: row.get(10)?,
    };
    profile.validate().map_err(to_from_sql_err)?;
    Ok(profile)
}
