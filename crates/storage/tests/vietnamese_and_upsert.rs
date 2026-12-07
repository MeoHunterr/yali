use std::error::Error;

use rusqlite::Connection;
use yali_core::{
    ChatMessage, Conversation, ConversationId, CoreError, GenerationParams, MessageId, Role,
    TokenMetrics,
};
use yali_storage::{
    Database, LATEST_SCHEMA_VERSION, MIGRATIONS, SqliteRepository, normalize_search_text,
    run_migrations, run_migrations_with,
};

fn make_conv(
    id: &str,
    title: &str,
    system_prompt: Option<&str>,
) -> Result<Conversation, CoreError> {
    Ok(Conversation {
        id: ConversationId::new(id)?,
        title: title.to_owned(),
        model_id: Some("qwen3-8b".to_owned()),
        params: GenerationParams {
            system_prompt: system_prompt.map(str::to_owned),
            ..GenerationParams::default()
        },
        messages: Vec::new(),
        active_leaf_id: None,
        created_at_unix_ms: 1_000,
        updated_at_unix_ms: 1_000,
    })
}

fn make_msg(
    id: &str,
    conv_id: &ConversationId,
    role: Role,
    content: &str,
    reasoning: Option<&str>,
    created_at: i64,
) -> Result<ChatMessage, CoreError> {
    Ok(ChatMessage {
        id: MessageId::new(id)?,
        conversation_id: conv_id.clone(),
        role,
        content: content.to_owned(),
        images: Vec::new(),
        reasoning_content: reasoning.map(str::to_owned),
        metrics: None,
        created_at_unix_ms: created_at,
        parent_id: None,
        model_label: None,
    })
}

#[test]
fn append_message_is_idempotent_after_mid_stream_save_and_updates_fts() -> Result<(), Box<dyn Error>>
{
    let mut db = Database::open_in_memory()?;
    let mut conv = make_conv("conv-race", "Mid-Stream Race", None)?;
    let user = make_msg("msg-user-1", &conv.id, Role::User, "Hello", None, 1_100)?;
    let partial_asst = make_msg(
        "msg-asst-1",
        &conv.id,
        Role::Assistant,
        "stale_partial_token",
        Some("draft_thought"),
        1_200,
    )?;
    conv.messages.push(user.clone());
    conv.messages.push(partial_asst);
    db.save_conversation(&conv)?;

    let mut final_asst = make_msg(
        "msg-asst-1",
        &conv.id,
        Role::Assistant,
        "Xin chào Đà Nẵng — Lập trình Tiếng Việt ở ĐẠI HỌC",
        Some("Suy luận Tiếng Việt chi tiết"),
        1_200,
    )?;
    final_asst.metrics = Some(TokenMetrics {
        prompt_tokens: 18,
        completion_tokens: 34,
        tokens_per_second: 61.2,
        elapsed_ms: 550,
        ttft_ms: None,
    });
    db.append_message(&final_asst)?;

    assert_eq!(db.count_messages()?, 2);
    let loaded = db
        .load_conversation(&conv.id)?
        .ok_or("missing conversation after upsert")?;
    assert_eq!(loaded.messages, vec![user, final_asst]);
    assert!(db.search_conversations("stale_partial_token")?.is_empty());
    assert!(db.search_conversations("draft_thought")?.is_empty());
    assert_eq!(db.search_conversations("tieng viet")?.len(), 1);
    assert_eq!(db.search_conversations("suy luan")?.len(), 1);

    let other = make_conv("conv-other", "Other", None)?;
    db.save_conversation(&other)?;
    let hijack = make_msg("msg-asst-1", &other.id, Role::User, "hijack", None, 2_000)?;
    assert!(matches!(
        CoreError::from(db.append_message(&hijack).err().ok_or("expected error")?),
        CoreError::Validation(_)
    ));
    Ok(())
}

#[test]
fn v4_database_migrates_to_v5_and_reindexes_existing_vietnamese_rows() -> Result<(), Box<dyn Error>>
{
    let mut conn = Connection::open_in_memory()?;
    assert_eq!(run_migrations_with(&mut conn, &MIGRATIONS[..4])?, 4);
    conn.execute(
        "INSERT INTO conversations (
            id, title, model_id, system_prompt, temperature, top_p,
            min_p, repeat_penalty, max_tokens, context_length, seed,
            thinking_enabled, vision_enabled, created_at, updated_at
         ) VALUES (
            'conv-v4', 'Du lịch Đà Nẵng', NULL, 'Hướng dẫn Tiếng Việt',
            0.7, 0.9, 0.05, 1.0, NULL, 4096, NULL, 0, 1, 1000, 1000
         )",
        [],
    )?;
    conn.execute(
        "INSERT INTO messages (
            id, conversation_id, role, content, attachments_json, reasoning_content,
            tokens_per_sec, prompt_tokens, completion_tokens, elapsed_ms, created_at
         ) VALUES (
            'msg-v4', 'conv-v4', 'assistant',
            'Xin chào Đà Nẵng — Lập trình Tiếng Việt ở ĐẠI HỌC',
            NULL, 'Phân tích Đa\u{0300} Nă\u{0303}ng', NULL, NULL, NULL, NULL, 1100
         )",
        [],
    )?;

    assert_eq!(run_migrations(&mut conn)?, LATEST_SCHEMA_VERSION);
    let title_norm: String = conn.query_row(
        "SELECT title_search FROM conversations WHERE id = 'conv-v4'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(title_norm, "du lich da nang");

    let msg_norm: String = conn.query_row(
        "SELECT content_search FROM messages WHERE id = 'msg-v4'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(
        msg_norm,
        "xin chao da nang — lap trinh tieng viet o dai hoc"
    );

    let fts_hits: i64 = conn.query_row(
        "SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH '\"da\"* AND \"nang\"*'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(fts_hits, 1);
    Ok(())
}

#[tokio::test]
async fn vietnamese_search_covers_diacritics_nfd_case_punctuation_and_hostile_queries()
-> Result<(), Box<dyn Error>> {
    let repo = SqliteRepository::open_in_memory()?;
    let conv = make_conv("conv-vn", "Ghi chú ĐẠI HỌC", None)?;
    repo.save_conversation(&conv).await?;
    repo.append_message(&make_msg(
        "msg-vn-1",
        &conv.id,
        Role::Assistant,
        "Xin chào Đà Nẵng — Lập trình Tiếng Việt ở ĐẠI HỌC",
        None,
        1_100,
    )?)
    .await?;

    let nfd_conv = make_conv("conv-nfd", "Đa\u{0300} Na\u{0306}\u{0303}ng NFD", None)?;
    repo.save_conversation(&nfd_conv).await?;

    for query in [
        "tieng viet",
        "Tiếng Việt",
        "TIẾNG VIỆT",
        "Tiê\u{0301}ng Viê\u{0323}t",
        "Da Nang",
        "Đà Nẵng",
        "đại học?",
        "ĐẠI HỌC",
        "Đa\u{0300} Nă\u{0303}ng",
        "Đa\u{0300} Na\u{0306}\u{0303}ng",
        "ieng",
    ] {
        let hits = repo.search_conversations(query).await?;
        assert!(
            hits.iter().any(|c| c.id == conv.id),
            "expected conv-vn to match query {query:?}, got {hits:?}"
        );
    }

    let nfd_hits = repo.search_conversations("Da Nang").await?;
    assert_eq!(nfd_hits.len(), 2);

    for hostile in [
        "\"unclosed",
        "OR AND *",
        "NEAR(a",
        "\"unclosed OR * ; DROP TABLE messages;--",
        "' OR '1'='1",
        "*** ))) (((\"\"",
    ] {
        let hits = repo.search_conversations(hostile).await?;
        assert!(
            hits.is_empty(),
            "hostile query {hostile:?} should not match"
        );
    }
    assert_eq!(repo.count_messages().await?, 1);
    Ok(())
}

#[test]
fn normalize_search_text_folds_all_vietnamese_vowels_d_stroke_and_nfd() {
    assert_eq!(
        normalize_search_text("ĐÀ NẴNG — Tiếng Việt ở ĐẠI HỌC"),
        "da nang — tieng viet o dai hoc"
    );
    assert_eq!(normalize_search_text("Đa\u{0300} Nă\u{0303}ng"), "da nang");
    assert_eq!(
        normalize_search_text(
            "àáảãạ ăằắẳẵặ âầấẩẫậ èéẻẽẹ êềếểễệ ìíỉĩị òóỏõọ ôồốổỗộ ơờớởỡợ ùúủũụ ưừứửữự ỳýỷỹỵ đĐ"
        ),
        "aaaaa aaaaaa aaaaaa eeeee eeeeee iiiii ooooo oooooo oooooo uuuuu uuuuuu yyyyy dd"
    );
    assert_eq!(normalize_search_text("C++ q4_k_m.gguf"), "c++ q4_k_m.gguf");
}
