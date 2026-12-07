use std::collections::HashSet;

use rusqlite::{OptionalExtension, Transaction, params};
use yali_core::{Conversation, ConversationId, CoreError, MessageId};

use crate::db::{Database, upsert_conversation_header};
use crate::error::StorageError;
use crate::rows::{upsert_message_row, validate_message_metrics};

impl Database {
    pub fn sync_conversation_messages(
        &mut self,
        conversation: &Conversation,
    ) -> Result<(), StorageError> {
        conversation.validate()?;
        for message in &conversation.messages {
            validate_message_metrics(message)?;
        }

        let keep_ids: HashSet<&str> = conversation
            .messages
            .iter()
            .map(|m| m.id.as_str())
            .collect();

        let tx = self.conn.transaction()?;
        upsert_conversation_header(&tx, conversation)?;

        let existing_ids: Vec<String> = {
            let mut stmt = tx.prepare("SELECT id FROM messages WHERE conversation_id = ?1")?;
            let rows = stmt.query_map(params![conversation.id.as_str()], |row| {
                row.get::<_, String>(0)
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };

        for old_id in existing_ids {
            if !keep_ids.contains(old_id.as_str()) {
                tx.execute(
                    "DELETE FROM messages WHERE conversation_id = ?1 AND id = ?2",
                    params![conversation.id.as_str(), old_id],
                )?;
            }
        }

        for message in &conversation.messages {
            upsert_message_row(&tx, message)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn truncate_messages_from(
        &mut self,
        conversation_id: &ConversationId,
        from_message_id: &MessageId,
        inclusive: bool,
    ) -> Result<u64, StorageError> {
        let tx = self.conn.transaction()?;
        let pivot: Option<(i64, i64)> = tx
            .query_row(
                "SELECT created_at, rowid
                 FROM messages
                 WHERE conversation_id = ?1 AND id = ?2",
                params![conversation_id.as_str(), from_message_id.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;

        let Some((pivot_created, pivot_rowid)) = pivot else {
            return Err(CoreError::NotFound {
                entity: "message".to_owned(),
                id: from_message_id.to_string(),
            }
            .into());
        };

        let deleted = if inclusive {
            tx.execute(
                "DELETE FROM messages
                 WHERE conversation_id = ?1
                   AND (created_at > ?2 OR (created_at = ?2 AND rowid >= ?3))",
                params![conversation_id.as_str(), pivot_created, pivot_rowid],
            )?
        } else {
            tx.execute(
                "DELETE FROM messages
                 WHERE conversation_id = ?1
                   AND (created_at > ?2 OR (created_at = ?2 AND rowid > ?3))",
                params![conversation_id.as_str(), pivot_created, pivot_rowid],
            )?
        };
        tx.commit()?;
        u64::try_from(deleted)
            .map_err(|_| StorageError::CorruptData("invalid deleted message count".into()))
    }

    pub fn fork_conversation(
        &mut self,
        source_id: &ConversationId,
        up_to_message_id: &MessageId,
        new_id: ConversationId,
        new_title: Option<String>,
        now_unix_ms: i64,
    ) -> Result<Conversation, StorageError> {
        let source = self
            .load_conversation(source_id)?
            .ok_or_else(|| CoreError::NotFound {
                entity: "conversation".to_owned(),
                id: source_id.to_string(),
            })?;
        let forked = source.fork_up_to(up_to_message_id, new_id, new_title, now_unix_ms)?;
        self.save_conversation(&forked)?;
        Ok(forked)
    }

    pub fn set_active_leaf(
        &mut self,
        conversation_id: &ConversationId,
        active_leaf_id: Option<&MessageId>,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "UPDATE conversations SET active_leaf_id = ?1 WHERE id = ?2",
            params![
                active_leaf_id.map(MessageId::as_str),
                conversation_id.as_str()
            ],
        )?;
        Ok(())
    }
}

pub(crate) fn backfill_message_tree_parents(tx: &Transaction<'_>) -> Result<(), StorageError> {
    let conv_ids: Vec<String> = {
        let mut stmt = tx.prepare("SELECT id FROM conversations")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    for conv_id in conv_ids {
        let msg_ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT id FROM messages WHERE conversation_id = ?1 ORDER BY created_at ASC, rowid ASC",
            )?;
            let rows = stmt.query_map(params![conv_id], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut prev: Option<&str> = None;
        for id in &msg_ids {
            tx.execute(
                "UPDATE messages SET parent_id = ?1 WHERE id = ?2",
                params![prev, id],
            )?;
            prev = Some(id.as_str());
        }
        tx.execute(
            "UPDATE conversations SET active_leaf_id = ?1 WHERE id = ?2",
            params![prev, conv_id],
        )?;
    }
    Ok(())
}
