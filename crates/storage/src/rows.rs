use rusqlite::{Connection, Row, params};
use yali_core::{
    ChatMessage, Conversation, ConversationId, CoreError, GenerationParams, ImageAttachment,
    KvCacheQuant, MessageId, Role, TokenMetrics,
};

use crate::error::StorageError;
use crate::search::normalize_search_text;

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

const UPSERT_MESSAGE_SQL: &str = "
INSERT INTO messages (
    id, conversation_id, parent_id, role, content, attachments_json, reasoning_content,
    model_label, tokens_per_sec, prompt_tokens, completion_tokens, elapsed_ms, ttft_ms,
    created_at, content_search, reasoning_search
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
ON CONFLICT(id) DO UPDATE SET
    parent_id = excluded.parent_id,
    role = excluded.role,
    content = excluded.content,
    attachments_json = excluded.attachments_json,
    reasoning_content = excluded.reasoning_content,
    model_label = excluded.model_label,
    tokens_per_sec = excluded.tokens_per_sec,
    prompt_tokens = excluded.prompt_tokens,
    completion_tokens = excluded.completion_tokens,
    elapsed_ms = excluded.elapsed_ms,
    ttft_ms = excluded.ttft_ms,
    created_at = excluded.created_at,
    content_search = excluded.content_search,
    reasoning_search = excluded.reasoning_search
WHERE messages.conversation_id = excluded.conversation_id";

pub(crate) fn upsert_message_row(
    conn: &Connection,
    message: &ChatMessage,
) -> Result<(), StorageError> {
    let (tps, prompt, completion, elapsed, ttft) = unpack_metrics(message.metrics.as_ref());
    let attachments_json = (!message.images.is_empty())
        .then(|| serde_json::to_string(&message.images))
        .transpose()?;
    let content_search = normalize_search_text(&message.content);
    let reasoning_search = message
        .reasoning_content
        .as_deref()
        .map_or_else(String::new, normalize_search_text);
    let updated = conn.execute(
        UPSERT_MESSAGE_SQL,
        params![
            message.id.as_str(),
            message.conversation_id.as_str(),
            message.parent_id.as_ref().map(MessageId::as_str),
            message.role.to_string(),
            message.content,
            attachments_json,
            message.reasoning_content,
            message.model_label,
            tps,
            prompt,
            completion,
            elapsed,
            ttft,
            message.created_at_unix_ms,
            content_search,
            reasoning_search,
        ],
    )?;
    if updated == 0 {
        return Err(CoreError::Validation(
            "message id already belongs to a different conversation".into(),
        )
        .into());
    }
    Ok(())
}

type UnpackedMetrics = (
    Option<f64>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
);

fn unpack_metrics(metrics: Option<&TokenMetrics>) -> UnpackedMetrics {
    match metrics {
        Some(m) => (
            Some(m.tokens_per_second),
            Some(i64::from(m.prompt_tokens)),
            Some(i64::from(m.completion_tokens)),
            Some(i64::from_ne_bytes(m.elapsed_ms.to_ne_bytes())),
            m.ttft_ms.map(|v| i64::from_ne_bytes(v.to_ne_bytes())),
        ),
        None => (None, None, None, None, None),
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
    let flash_attn_raw: i64 = row.get(13)?;
    let kv_quant_raw: String = row.get(14)?;
    let kv_cache_quant =
        KvCacheQuant::from_db_str(&kv_quant_raw).ok_or_else(|| invalid_col("kv_cache_quant"))?;
    let active_leaf_id = row
        .get::<_, Option<String>>(15)?
        .map(MessageId::new)
        .transpose()
        .map_err(to_from_sql_err)?;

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
            flash_attention: flash_attn_raw != 0,
            kv_cache_quant,
        },
        messages: Vec::new(),
        active_leaf_id,
        created_at_unix_ms: row.get(16)?,
        updated_at_unix_ms: row.get(17)?,
    };
    conv.validate().map_err(to_from_sql_err)?;
    Ok(conv)
}

pub(crate) fn map_message_row(row: &Row<'_>) -> rusqlite::Result<ChatMessage> {
    let id = MessageId::new(row.get::<_, String>(0)?).map_err(to_from_sql_err)?;
    let conversation_id = ConversationId::new(row.get::<_, String>(1)?).map_err(to_from_sql_err)?;
    let parent_id = row
        .get::<_, Option<String>>(2)?
        .map(MessageId::new)
        .transpose()
        .map_err(to_from_sql_err)?;
    let role_str: String = row.get(3)?;
    let role = match role_str.as_str() {
        "system" => Role::System,
        "user" => Role::User,
        "assistant" => Role::Assistant,
        _ => return Err(invalid_col("role")),
    };

    let attachments_raw: Option<String> = row.get(5)?;
    let images: Vec<ImageAttachment> = match attachments_raw {
        Some(raw) if !raw.trim().is_empty() => {
            serde_json::from_str(&raw).map_err(to_from_sql_err)?
        }
        _ => Vec::new(),
    };

    let tps: Option<f64> = row.get(8)?;
    let prompt: Option<i64> = row.get(9)?;
    let completion: Option<i64> = row.get(10)?;
    let elapsed: Option<i64> = row.get(11)?;
    let ttft: Option<i64> = row.get(12)?;
    let metrics = match (tps, prompt, completion) {
        (Some(tokens_per_second), Some(p), Some(c)) => Some(TokenMetrics {
            prompt_tokens: u32::try_from(p).map_err(|_| invalid_col("prompt_tokens"))?,
            completion_tokens: u32::try_from(c).map_err(|_| invalid_col("completion_tokens"))?,
            tokens_per_second,
            elapsed_ms: elapsed.map_or(0, |e| u64::from_ne_bytes(e.to_ne_bytes())),
            ttft_ms: ttft.map(|v| u64::from_ne_bytes(v.to_ne_bytes())),
        }),
        _ => None,
    };

    let msg = ChatMessage {
        id,
        conversation_id,
        parent_id,
        role,
        content: row.get(4)?,
        images,
        reasoning_content: row.get(6)?,
        model_label: row.get(7)?,
        metrics,
        created_at_unix_ms: row.get(13)?,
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
