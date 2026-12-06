use rusqlite::{Connection, Row, params};
use yali_core::{
    ChatMessage, Conversation, ConversationId, CoreError, GenerationParams, ImageAttachment,
    MessageId, Role, TokenMetrics,
};

use crate::error::StorageError;

pub(crate) fn validate_message_metrics(message: &ChatMessage) -> Result<(), CoreError> {
    if let Some(metrics) = &message.metrics
        && (!metrics.tokens_per_second.is_finite() || metrics.tokens_per_second < 0.0)
    {
        return Err(CoreError::Validation(
            "tokens_per_second must be finite and non-negative".to_owned(),
        ));
    }
    Ok(())
}

pub(crate) fn insert_message_row(
    conn: &Connection,
    message: &ChatMessage,
) -> Result<(), StorageError> {
    let (tps, prompt, completion, elapsed) = unpack_metrics(message.metrics.as_ref());
    let attachments_json = (!message.images.is_empty())
        .then(|| serde_json::to_string(&message.images))
        .transpose()?;
    conn.execute(
        "INSERT INTO messages (
            id, conversation_id, role, content, attachments_json, reasoning_content,
            tokens_per_sec, prompt_tokens, completion_tokens, elapsed_ms, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            message.id.as_str(),
            message.conversation_id.as_str(),
            message.role.to_string(),
            message.content,
            attachments_json,
            message.reasoning_content,
            tps,
            prompt,
            completion,
            elapsed,
            message.created_at_unix_ms,
        ],
    )?;
    Ok(())
}

pub(crate) fn upsert_message_row(
    conn: &Connection,
    message: &ChatMessage,
) -> Result<(), StorageError> {
    let (tps, prompt, completion, elapsed) = unpack_metrics(message.metrics.as_ref());
    let attachments_json = (!message.images.is_empty())
        .then(|| serde_json::to_string(&message.images))
        .transpose()?;
    let updated = conn.execute(
        "INSERT INTO messages (
            id, conversation_id, role, content, attachments_json, reasoning_content,
            tokens_per_sec, prompt_tokens, completion_tokens, elapsed_ms, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(id) DO UPDATE SET
            role = excluded.role,
            content = excluded.content,
            attachments_json = excluded.attachments_json,
            reasoning_content = excluded.reasoning_content,
            tokens_per_sec = excluded.tokens_per_sec,
            prompt_tokens = excluded.prompt_tokens,
            completion_tokens = excluded.completion_tokens,
            elapsed_ms = excluded.elapsed_ms,
            created_at = excluded.created_at
         WHERE messages.conversation_id = excluded.conversation_id",
        params![
            message.id.as_str(),
            message.conversation_id.as_str(),
            message.role.to_string(),
            message.content,
            attachments_json,
            message.reasoning_content,
            tps,
            prompt,
            completion,
            elapsed,
            message.created_at_unix_ms,
        ],
    )?;
    if updated == 0 {
        return Err(CoreError::Validation(
            "message id already belongs to a different conversation".to_owned(),
        )
        .into());
    }
    Ok(())
}

fn unpack_metrics(
    metrics: Option<&TokenMetrics>,
) -> (Option<f64>, Option<i64>, Option<i64>, Option<i64>) {
    match metrics {
        Some(m) => (
            Some(m.tokens_per_second),
            Some(i64::from(m.prompt_tokens)),
            Some(i64::from(m.completion_tokens)),
            Some(i64::from_ne_bytes(m.elapsed_ms.to_ne_bytes())),
        ),
        None => (None, None, None, None),
    }
}

pub(crate) fn map_conversation_row(row: &Row<'_>) -> rusqlite::Result<Conversation> {
    let raw_id: String = row.get(0)?;
    let id = ConversationId::new(raw_id).map_err(to_from_sql_err)?;
    let max_tokens_raw: Option<i64> = row.get(8)?;
    let max_tokens = max_tokens_raw
        .map(|v| u32::try_from(v).map_err(|_| invalid_col("max_tokens")))
        .transpose()?;
    let context_raw: i64 = row.get(9)?;
    let context_length = u32::try_from(context_raw).map_err(|_| invalid_col("context_length"))?;
    let thinking_raw: i64 = row.get(11)?;
    let vision_raw: i64 = row.get(12)?;

    let conv = Conversation {
        id,
        title: row.get(1)?,
        model_id: row.get(2)?,
        params: GenerationParams {
            system_prompt: row.get(3)?,
            temperature: row.get(4)?,
            top_p: row.get(5)?,
            min_p: row.get(6)?,
            repeat_penalty: row.get(7)?,
            max_tokens,
            context_length,
            seed: row.get(10)?,
            thinking_enabled: thinking_raw != 0,
            vision_enabled: vision_raw != 0,
        },
        messages: Vec::new(),
        created_at_unix_ms: row.get(13)?,
        updated_at_unix_ms: row.get(14)?,
    };
    conv.validate().map_err(to_from_sql_err)?;
    Ok(conv)
}

pub(crate) fn map_message_row(row: &Row<'_>) -> rusqlite::Result<ChatMessage> {
    let id = MessageId::new(row.get::<_, String>(0)?).map_err(to_from_sql_err)?;
    let conversation_id = ConversationId::new(row.get::<_, String>(1)?).map_err(to_from_sql_err)?;
    let role_str: String = row.get(2)?;
    let role = match role_str.as_str() {
        "system" => Role::System,
        "user" => Role::User,
        "assistant" => Role::Assistant,
        _ => return Err(invalid_col("role")),
    };

    let attachments_raw: Option<String> = row.get(4)?;
    let images: Vec<ImageAttachment> = match attachments_raw {
        Some(raw) if !raw.trim().is_empty() => {
            serde_json::from_str(&raw).map_err(to_from_sql_err)?
        }
        _ => Vec::new(),
    };

    let tps: Option<f64> = row.get(6)?;
    let prompt: Option<i64> = row.get(7)?;
    let completion: Option<i64> = row.get(8)?;
    let elapsed: Option<i64> = row.get(9)?;
    let metrics = match (tps, prompt, completion) {
        (Some(tokens_per_second), Some(p), Some(c)) => Some(TokenMetrics {
            prompt_tokens: u32::try_from(p).map_err(|_| invalid_col("prompt_tokens"))?,
            completion_tokens: u32::try_from(c).map_err(|_| invalid_col("completion_tokens"))?,
            tokens_per_second,
            elapsed_ms: elapsed.map_or(0, |e| u64::from_ne_bytes(e.to_ne_bytes())),
        }),
        _ => None,
    };

    let msg = ChatMessage {
        id,
        conversation_id,
        role,
        content: row.get(3)?,
        images,
        reasoning_content: row.get(5)?,
        metrics,
        created_at_unix_ms: row.get(10)?,
    };
    msg.validate().map_err(to_from_sql_err)?;
    validate_message_metrics(&msg).map_err(to_from_sql_err)?;
    Ok(msg)
}

pub(crate) fn invalid_col(col: &'static str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Text,
        Box::new(StorageError::CorruptData(format!("invalid column: {col}"))),
    )
}

pub(crate) fn to_from_sql_err(
    err: impl std::error::Error + Send + Sync + 'static,
) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(err))
}
