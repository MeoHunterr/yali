use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};
use yali_core::{ChatMessage, Conversation, ConversationId, CoreError};

use crate::error::StorageError;
use crate::fs_perms::{prepare_database_path, tighten_database_sidecars};
use crate::rows::{
    map_conversation_row, map_message_row, upsert_message_row, validate_message_metrics,
};
use crate::schema::{current_schema_version, run_migrations};
use crate::search::normalize_search_text;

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
                        thinking_enabled, vision_enabled, flash_attention, kv_cache_quant,
                        active_leaf_id, created_at, updated_at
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
                    thinking_enabled, vision_enabled, flash_attention, kv_cache_quant,
                    active_leaf_id, created_at, updated_at
             FROM conversations
             ORDER BY updated_at DESC, created_at DESC, id ASC",
        )?;
        let rows = stmt.query_map([], map_conversation_row)?;
        let mut conversations: Vec<Conversation> = rows.collect::<Result<Vec<_>, _>>()?;
        if conversations.is_empty() {
            return Ok(conversations);
        }
        let mut by_conv = self.load_all_messages_grouped()?;
        for conv in &mut conversations {
            if let Some(msgs) = by_conv.remove(conv.id.as_str()) {
                conv.messages = msgs;
            }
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

        upsert_message_row(&tx, message)?;
        tx.execute(
            "UPDATE conversations
             SET updated_at = MAX(updated_at, ?1),
                 active_leaf_id = CASE
                     WHEN active_leaf_id IS NULL OR active_leaf_id = ?3 THEN ?2
                     ELSE active_leaf_id
                 END
             WHERE id = ?4",
            params![
                message.created_at_unix_ms,
                message.id.as_str(),
                message.parent_id.as_ref().map(yali_core::MessageId::as_str),
                message.conversation_id.as_str(),
            ],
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

    fn load_messages_for_conversation(
        &self,
        conversation_id: &ConversationId,
    ) -> Result<Vec<ChatMessage>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, conversation_id, parent_id, role, content, attachments_json,
                    reasoning_content, model_label, tokens_per_sec, prompt_tokens,
                    completion_tokens, elapsed_ms, ttft_ms, created_at
             FROM messages
             WHERE conversation_id = ?1
             ORDER BY created_at ASC, rowid ASC",
        )?;
        let rows = stmt.query_map(params![conversation_id.as_str()], map_message_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    fn load_all_messages_grouped(
        &self,
    ) -> Result<std::collections::HashMap<String, Vec<ChatMessage>>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, conversation_id, parent_id, role, content, attachments_json,
                    reasoning_content, model_label, tokens_per_sec, prompt_tokens,
                    completion_tokens, elapsed_ms, ttft_ms, created_at
             FROM messages
             ORDER BY created_at ASC, rowid ASC",
        )?;
        let rows = stmt.query_map([], map_message_row)?;
        let mut grouped: std::collections::HashMap<String, Vec<ChatMessage>> =
            std::collections::HashMap::new();
        for row in rows {
            let msg = row?;
            grouped
                .entry(msg.conversation_id.as_str().to_owned())
                .or_default()
                .push(msg);
        }
        Ok(grouped)
    }
}

const UPSERT_CONVERSATION_SQL: &str = "
INSERT INTO conversations (
    id, title, model_id, system_prompt, temperature, top_p,
    min_p, repeat_penalty, max_tokens, context_length, seed,
    thinking_enabled, vision_enabled, flash_attention, kv_cache_quant,
    active_leaf_id, created_at, updated_at, title_search, system_prompt_search
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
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
    flash_attention = excluded.flash_attention,
    kv_cache_quant = excluded.kv_cache_quant,
    active_leaf_id = excluded.active_leaf_id,
    created_at = excluded.created_at,
    updated_at = excluded.updated_at,
    title_search = excluded.title_search,
    system_prompt_search = excluded.system_prompt_search";

pub(crate) fn upsert_conversation_header(
    conn: &Connection,
    conversation: &Conversation,
) -> Result<(), StorageError> {
    let title_search = normalize_search_text(&conversation.title);
    let system_prompt_search = conversation
        .params
        .system_prompt
        .as_deref()
        .map_or_else(String::new, normalize_search_text);
    conn.execute(
        UPSERT_CONVERSATION_SQL,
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
            i64::from(conversation.params.flash_attention),
            conversation.params.kv_cache_quant.as_cli_arg(),
            conversation
                .active_leaf_id
                .as_ref()
                .map(yali_core::MessageId::as_str),
            conversation.created_at_unix_ms,
            conversation.updated_at_unix_ms,
            title_search,
            system_prompt_search,
        ],
    )?;
    Ok(())
}
