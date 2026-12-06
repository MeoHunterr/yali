use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};
use yali_core::{ChatMessage, Conversation, ConversationId, CoreError};

use crate::error::StorageError;
use crate::fs_perms::{prepare_database_path, tighten_database_sidecars};
use crate::rows::{
    insert_message_row, map_conversation_row, map_message_row, upsert_message_row,
    validate_message_metrics,
};
use crate::schema::{current_schema_version, run_migrations};

const DEFAULT_BUSY_TIMEOUT: Duration = Duration::from_millis(5_000);

pub struct Database {
    pub(crate) conn: Connection,
}

impl Database {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let path = path.as_ref();
        prepare_database_path(path)?;
        let conn = Connection::open(path)?;
        let db = Self::from_connection(conn)?;
        tighten_database_sidecars(path)?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
        Self::from_connection(conn)
    }

    fn from_connection(mut conn: Connection) -> Result<Self, StorageError> {
        conn.busy_timeout(DEFAULT_BUSY_TIMEOUT)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA secure_delete = ON;",
        )?;
        run_migrations(&mut conn)?;
        Ok(Self { conn })
    }

    pub fn secure_delete_enabled(&self) -> Result<bool, StorageError> {
        let raw = self
            .conn
            .pragma_query_value(None, "secure_delete", |row| row.get::<_, i64>(0))?;
        Ok(raw != 0)
    }

    pub fn schema_version(&self) -> Result<u32, StorageError> {
        current_schema_version(&self.conn)
    }

    pub fn journal_mode(&self) -> Result<String, StorageError> {
        let mode = self
            .conn
            .pragma_query_value(None, "journal_mode", |row| row.get::<_, String>(0))?;
        Ok(mode)
    }

    pub fn foreign_keys_enabled(&self) -> Result<bool, StorageError> {
        let raw = self
            .conn
            .pragma_query_value(None, "foreign_keys", |row| row.get::<_, i64>(0))?;
        Ok(raw != 0)
    }

    pub fn save_conversation(&mut self, conversation: &Conversation) -> Result<(), StorageError> {
        conversation.validate()?;
        for message in &conversation.messages {
            validate_message_metrics(message)?;
        }

        let tx = self.conn.transaction()?;
        upsert_conversation_header(&tx, conversation)?;

        for message in &conversation.messages {
            upsert_message_row(&tx, message)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn load_conversation(
        &self,
        id: &ConversationId,
    ) -> Result<Option<Conversation>, StorageError> {
        let mut conv = self
            .conn
            .query_row(
                "SELECT id, title, model_id, system_prompt, temperature, top_p,
                        min_p, repeat_penalty, max_tokens, context_length, seed,
                        thinking_enabled, vision_enabled, created_at, updated_at
                 FROM conversations
                 WHERE id = ?1",
                params![id.as_str()],
                map_conversation_row,
            )
            .optional()?;

        if let Some(ref mut conversation) = conv {
            conversation.messages = self.load_messages_for_conversation(&conversation.id)?;
        }
        Ok(conv)
    }

    pub fn list_conversations(&self) -> Result<Vec<Conversation>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, model_id, system_prompt, temperature, top_p,
                    min_p, repeat_penalty, max_tokens, context_length, seed,
                    thinking_enabled, vision_enabled, created_at, updated_at
             FROM conversations
             ORDER BY updated_at DESC, created_at DESC, id ASC",
        )?;
        let rows = stmt.query_map([], map_conversation_row)?;
        let mut conversations = Vec::new();
        for row in rows {
            let mut conv = row?;
            conv.messages = self.load_messages_for_conversation(&conv.id)?;
            conversations.push(conv);
        }
        Ok(conversations)
    }

    pub fn delete_conversation(&mut self, id: &ConversationId) -> Result<(), StorageError> {
        self.conn.execute(
            "DELETE FROM conversations WHERE id = ?1",
            params![id.as_str()],
        )?;
        Ok(())
    }

    pub fn append_message(&mut self, message: &ChatMessage) -> Result<(), StorageError> {
        message.validate()?;
        validate_message_metrics(message)?;

        let tx = self.conn.transaction()?;
        let exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM conversations WHERE id = ?1",
                params![message.conversation_id.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Err(CoreError::NotFound {
                entity: "conversation".to_owned(),
                id: message.conversation_id.to_string(),
            }
            .into());
        }

        insert_message_row(&tx, message)?;
        tx.execute(
            "UPDATE conversations
             SET updated_at = MAX(updated_at, ?1)
             WHERE id = ?2",
            params![message.created_at_unix_ms, message.conversation_id.as_str()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn count_messages(&self) -> Result<u64, StorageError> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM messages", [], |row| row.get(0))?;
        u64::try_from(count).map_err(|_| StorageError::CorruptData("negative message count".into()))
    }

    pub fn search_conversations(&self, query: &str) -> Result<Vec<Conversation>, StorageError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return self.list_conversations();
        }

        let ids = if let Some(fts_query) = build_fts_prefix_query(trimmed) {
            let matched = self.search_ids_fts(&fts_query)?;
            if matched.is_empty() {
                self.search_ids_substring(trimmed)?
            } else {
                matched
            }
        } else {
            self.search_ids_substring(trimmed)?
        };

        let mut results = Vec::with_capacity(ids.len());
        for raw_id in ids {
            let conv_id = ConversationId::new(raw_id)?;
            if let Some(conv) = self.load_conversation(&conv_id)? {
                results.push(conv);
            }
        }
        Ok(results)
    }

    fn load_messages_for_conversation(
        &self,
        conversation_id: &ConversationId,
    ) -> Result<Vec<ChatMessage>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, conversation_id, role, content, attachments_json, reasoning_content,
                    tokens_per_sec, prompt_tokens, completion_tokens, elapsed_ms, created_at
             FROM messages
             WHERE conversation_id = ?1
             ORDER BY created_at ASC, rowid ASC",
        )?;
        let rows = stmt.query_map(params![conversation_id.as_str()], map_message_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    fn search_ids_fts(&self, fts_query: &str) -> Result<Vec<String>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id
             FROM conversations c
             WHERE c.id IN (
                 SELECT conversation_id FROM conversations_fts WHERE conversations_fts MATCH ?1
                 UNION
                 SELECT conversation_id FROM messages_fts WHERE messages_fts MATCH ?1
             )
             ORDER BY c.updated_at DESC, c.created_at DESC, c.id ASC",
        )?;
        let rows = stmt.query_map(params![fts_query], |row| row.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    fn search_ids_substring(&self, needle: &str) -> Result<Vec<String>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id
             FROM conversations c
             WHERE INSTR(LOWER(c.title), LOWER(?1)) > 0
                OR INSTR(LOWER(COALESCE(c.system_prompt, '')), LOWER(?1)) > 0
                OR EXISTS (
                    SELECT 1 FROM messages m
                    WHERE m.conversation_id = c.id
                      AND (
                          INSTR(LOWER(m.content), LOWER(?1)) > 0
                          OR INSTR(LOWER(COALESCE(m.reasoning_content, '')), LOWER(?1)) > 0
                      )
                )
             ORDER BY c.updated_at DESC, c.created_at DESC, c.id ASC",
        )?;
        let rows = stmt.query_map(params![needle], |row| row.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }
}

fn build_fts_prefix_query(trimmed: &str) -> Option<String> {
    if !trimmed
        .chars()
        .all(|ch| ch.is_alphanumeric() || ch.is_whitespace())
    {
        return None;
    }
    let tokens: Vec<String> = trimmed
        .split_whitespace()
        .map(|tok| format!("\"{tok}\"*"))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" AND "))
    }
}

pub(crate) fn upsert_conversation_header(
    conn: &Connection,
    conversation: &Conversation,
) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO conversations (
            id, title, model_id, system_prompt, temperature, top_p,
            min_p, repeat_penalty, max_tokens, context_length, seed,
            thinking_enabled, vision_enabled, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
         ON CONFLICT(id) DO UPDATE SET
            title = excluded.title,
            model_id = excluded.model_id,
            system_prompt = excluded.system_prompt,
            temperature = excluded.temperature,
            top_p = excluded.top_p,
            min_p = excluded.min_p,
            repeat_penalty = excluded.repeat_penalty,
            max_tokens = excluded.max_tokens,
            context_length = excluded.context_length,
            seed = excluded.seed,
            thinking_enabled = excluded.thinking_enabled,
            vision_enabled = excluded.vision_enabled,
            created_at = excluded.created_at,
            updated_at = excluded.updated_at",
        params![
            conversation.id.as_str(),
            conversation.title,
            conversation.model_id,
            conversation.params.system_prompt,
            conversation.params.temperature,
            conversation.params.top_p,
            conversation.params.min_p,
            conversation.params.repeat_penalty,
            conversation.params.max_tokens.map(i64::from),
            i64::from(conversation.params.context_length),
            conversation.params.seed,
            i64::from(conversation.params.thinking_enabled),
            i64::from(conversation.params.vision_enabled),
            conversation.created_at_unix_ms,
            conversation.updated_at_unix_ms,
        ],
    )?;
    Ok(())
}
