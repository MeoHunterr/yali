use std::path::Path;

use rusqlite::{Connection, params};
use yali_core::{
    ChatMessage, Conversation, ConversationId, GenerationParams, MessageId, Role, TokenMetrics,
};
use yali_storage::{
    Database, LATEST_SCHEMA_VERSION, MIGRATIONS, SqliteRepository, run_migrations,
    run_migrations_with,
};

fn seed_legacy_v6_linear_db(db_path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut raw = Connection::open(db_path)?;
    raw.execute_batch("PRAGMA foreign_keys = ON;")?;
    assert_eq!(run_migrations_with(&mut raw, &MIGRATIONS[..6])?, 6);
    raw.execute(
        "INSERT INTO conversations (
            id, title, model_id, system_prompt, temperature, top_p,
            min_p, repeat_penalty, max_tokens, context_length, seed,
            thinking_enabled, vision_enabled, flash_attention, kv_cache_quant,
            created_at, updated_at, title_search, system_prompt_search
         ) VALUES ('c1', 'Phở bò', 'm-a', NULL, 0.7, 0.9, 0.05, 1.0, NULL, 4096, NULL,
                   0, 1, 1, 'f16', 100, 400, 'pho bo', '')",
        [],
    )?;
    let rows = [
        (
            "m1",
            "user",
            "Hỏi về lập trình Rust",
            "hoi ve lap trinh rust",
            100_i64,
        ),
        (
            "m2",
            "assistant",
            "Trả lời nhánh gốc về đồng bộ",
            "tra loi nhanh goc ve dong bo",
            200,
        ),
        (
            "m3",
            "user",
            "Câu hỏi nối tiếp nhánh 1",
            "cau hoi noi tiep nhanh 1",
            300,
        ),
        (
            "m4",
            "assistant",
            "Kết luận chi tiết nhánh 1",
            "ket luan chi tiet nhanh 1",
            400,
        ),
    ];
    for (id, role, content, norm, ts) in rows {
        raw.execute(
            "INSERT INTO messages (
                id, conversation_id, role, content, created_at, content_search, reasoning_search
             ) VALUES (?1, 'c1', ?2, ?3, ?4, ?5, '')",
            params![id, role, content, ts, norm],
        )?;
    }
    Ok(())
}

#[test]
fn v6_linear_db_migrates_to_v7_with_parent_backfill_branching_and_vn_fts()
-> Result<(), Box<dyn std::error::Error>> {
    let explicit_dir = std::env::var("YALI_P29_SANDBOX_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let dir = match explicit_dir {
        Some(ref d) => std::path::PathBuf::from(d),
        None => std::env::temp_dir().join(format!("yali-v7-mig-{}", std::process::id())),
    };
    if explicit_dir.is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    std::fs::create_dir_all(&dir)?;
    let db_path = dir.join("legacy-v6.db");
    let _ = std::fs::remove_file(&db_path);
    seed_legacy_v6_linear_db(&db_path)?;

    let mut db = Database::open(&db_path)?;
    assert_eq!(db.schema_version()?, LATEST_SCHEMA_VERSION);
    let cid = ConversationId::new("c1")?;
    let conv = db.load_conversation(&cid)?.ok_or("missing migrated conv")?;
    assert_eq!(conv.messages.len(), 4);
    assert_eq!(conv.messages[0].parent_id, None);
    assert_eq!(conv.messages[1].parent_id, Some(MessageId::new("m1")?));
    assert_eq!(conv.messages[2].parent_id, Some(MessageId::new("m2")?));
    assert_eq!(conv.messages[3].parent_id, Some(MessageId::new("m3")?));
    assert_eq!(conv.active_leaf_id, Some(MessageId::new("m4")?));

    let m2_v2 = regenerated_sibling(&cid)?;
    db.append_message(&m2_v2)?;
    db.set_active_leaf(&cid, Some(&m2_v2.id))?;
    verify_reopened_branches(&db_path, &cid, &m2_v2)?;

    if explicit_dir.is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    Ok(())
}

fn regenerated_sibling(cid: &ConversationId) -> Result<ChatMessage, Box<dyn std::error::Error>> {
    Ok(ChatMessage {
        id: MessageId::new("m2-v2")?,
        conversation_id: cid.clone(),
        parent_id: Some(MessageId::new("m1")?),
        role: Role::Assistant,
        content: "Nhánh tái tạo với giải thích điện toán đám mây".to_owned(),
        images: Vec::new(),
        reasoning_content: None,
        model_label: Some("Qwen3-0.6B (Q8_0)".to_owned()),
        metrics: Some(TokenMetrics {
            prompt_tokens: 18,
            completion_tokens: 32,
            tokens_per_second: 124.3,
            elapsed_ms: 260,
            ttft_ms: Some(52),
        }),
        created_at_unix_ms: 500,
    })
}

fn verify_reopened_branches(
    db_path: &Path,
    cid: &ConversationId,
    m2_v2: &ChatMessage,
) -> Result<(), Box<dyn std::error::Error>> {
    let reopened = Database::open(db_path)?;
    let mut loaded = reopened.load_conversation(cid)?.ok_or("missing conv")?;
    assert_eq!(loaded.active_leaf_id, Some(m2_v2.id.clone()));
    assert_eq!(loaded.active_branch().len(), 2);
    let active_asst = loaded.active_branch()[1];
    assert_eq!(
        active_asst.model_label.as_deref(),
        Some("Qwen3-0.6B (Q8_0)")
    );
    assert_eq!(
        active_asst.metrics.as_ref().and_then(|m| m.ttft_ms),
        Some(52)
    );
    assert_eq!(
        loaded.sibling_nav(&m2_v2.id).map(|n| (n.index, n.total)),
        Some((1, 2))
    );

    let switched_leaf = loaded
        .select_branch(&MessageId::new("m2")?, None)
        .ok_or("failed switching back to m2")?;
    assert_eq!(switched_leaf, MessageId::new("m4")?);
    assert_eq!(loaded.active_branch().len(), 4);
    assert_eq!(reopened.search_conversations("ket luan nhanh 1")?.len(), 1);
    assert_eq!(reopened.search_conversations("dien toan dam may")?.len(), 1);

    let forked = loaded.fork_up_to(
        &MessageId::new("m4")?,
        ConversationId::new("c1-fork")?,
        None,
        600,
    )?;
    assert_eq!(forked.messages.len(), 4);
    assert!(forked.messages.iter().all(|m| m.content != m2_v2.content));
    Ok(())
}

fn make_branch_msg(
    id: &str,
    cid: &ConversationId,
    parent: Option<&MessageId>,
    role: Role,
    content: &str,
    model_label: Option<&str>,
) -> Result<ChatMessage, Box<dyn std::error::Error>> {
    Ok(ChatMessage {
        id: MessageId::new(id)?,
        conversation_id: cid.clone(),
        parent_id: parent.cloned(),
        role,
        content: content.to_owned(),
        images: Vec::new(),
        reasoning_content: None,
        model_label: model_label.map(str::to_owned),
        metrics: None,
        created_at_unix_ms: 10,
    })
}

#[tokio::test]
async fn repository_set_active_leaf_persists_selected_branch()
-> Result<(), Box<dyn std::error::Error>> {
    let repo = SqliteRepository::open_in_memory()?;
    let cid = ConversationId::new("c-branch")?;
    let u1 = make_branch_msg("u1", &cid, None, Role::User, "hi", None)?;
    let a1 = make_branch_msg("a1", &cid, Some(&u1.id), Role::Assistant, "v1", Some("A"))?;
    let a2 = make_branch_msg("a2", &cid, Some(&u1.id), Role::Assistant, "v2", Some("B"))?;
    let a1_id = a1.id.clone();
    let a2_id = a2.id.clone();
    let conv = Conversation {
        id: cid.clone(),
        title: "Tree".to_owned(),
        model_id: None,
        params: GenerationParams::default(),
        messages: vec![u1, a1, a2],
        active_leaf_id: Some(a2_id),
        created_at_unix_ms: 1,
        updated_at_unix_ms: 10,
    };
    repo.save_conversation(&conv).await?;
    repo.set_active_leaf(&cid, Some(a1_id.clone())).await?;
    let loaded = repo.load_conversation(&cid).await?.ok_or("missing conv")?;
    assert_eq!(loaded.active_leaf_id, Some(a1_id));
    assert_eq!(loaded.active_branch()[1].content, "v1");

    let mut conn = Connection::open_in_memory()?;
    assert_eq!(run_migrations(&mut conn)?, LATEST_SCHEMA_VERSION);
    assert_eq!(run_migrations(&mut conn)?, LATEST_SCHEMA_VERSION);
    Ok(())
}
