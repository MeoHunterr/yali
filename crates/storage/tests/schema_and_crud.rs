use std::error::Error;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use yali_core::{
    BackendKind, ChatMessage, Conversation, ConversationId, CoreError, GenerationParams,
    GgufMetadata, MessageId, ModelDescriptor, Role, TokenMetrics,
};
use yali_storage::{
    Database, LATEST_SCHEMA_VERSION, Migration, StorageError, current_schema_version,
    run_migrations, run_migrations_with,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct UiPrefs {
    theme: String,
    font_size: u16,
    show_reasoning: bool,
}

fn make_conversation(id: &str, title: &str, created: i64) -> Result<Conversation, CoreError> {
    Ok(Conversation {
        id: ConversationId::new(id)?,
        title: title.to_owned(),
        model_id: Some("qwen2.5-7b-q4".to_owned()),
        params: GenerationParams {
            temperature: 0.4,
            top_p: 0.85,
            min_p: 0.05,
            repeat_penalty: 1.0,
            max_tokens: Some(2048),
            context_length: 16384,
            seed: None,
            system_prompt: Some("Answer directly.".to_owned()),
            thinking_enabled: true,
            vision_enabled: false,
            flash_attention: true,
            kv_cache_quant: yali_core::KvCacheQuant::Q8_0,
        },
        messages: Vec::new(),
        created_at_unix_ms: created,
        updated_at_unix_ms: created,
        active_leaf_id: None,
    })
}

fn make_message(
    id: &str,
    conv_id: &ConversationId,
    role: Role,
    content: &str,
    created: i64,
) -> Result<ChatMessage, CoreError> {
    Ok(ChatMessage {
        id: MessageId::new(id)?,
        conversation_id: conv_id.clone(),
        role,
        content: content.to_owned(),
        images: Vec::new(),
        reasoning_content: None,
        metrics: None,
        created_at_unix_ms: created,
        parent_id: None,
        model_label: None,
    })
}

#[test]
fn pragmas_and_initial_migration_apply_cleanly() -> Result<(), Box<dyn Error>> {
    let db = Database::open_in_memory()?;
    assert_eq!(db.schema_version()?, LATEST_SCHEMA_VERSION);
    assert!(db.foreign_keys_enabled()?);
    assert_eq!(db.journal_mode()?.to_lowercase(), "memory");

    let mut raw = Connection::open_in_memory()?;
    assert_eq!(current_schema_version(&raw)?, 0);
    assert_eq!(run_migrations(&mut raw)?, LATEST_SCHEMA_VERSION);
    assert_eq!(run_migrations(&mut raw)?, LATEST_SCHEMA_VERSION);
    Ok(())
}

#[test]
fn versioned_migrations_upgrade_rollback_and_reject_invalid() -> Result<(), Box<dyn Error>> {
    let mut conn = Connection::open_in_memory()?;
    let v1 = [Migration {
        version: 1,
        name: "v1",
        sql: "CREATE TABLE items (id INTEGER PRIMARY KEY, label TEXT NOT NULL);",
    }];
    assert_eq!(run_migrations_with(&mut conn, &v1)?, 1);
    conn.execute("INSERT INTO items (id, label) VALUES (1, 'alpha')", [])?;

    let v2 = [
        v1[0],
        Migration {
            version: 2,
            name: "v2",
            sql: "ALTER TABLE items ADD COLUMN tag TEXT NOT NULL DEFAULT 'general';",
        },
    ];
    assert_eq!(run_migrations_with(&mut conn, &v2)?, 2);
    let row: (String, String) =
        conn.query_row("SELECT label, tag FROM items WHERE id = 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    assert_eq!(row, ("alpha".to_owned(), "general".to_owned()));

    let broken_v3 = [
        v2[0],
        v2[1],
        Migration {
            version: 3,
            name: "broken_v3",
            sql: "CREATE TABLE temp_v3 (id INT); INVALID SQL SYNTAX HERE;",
        },
    ];
    assert!(run_migrations_with(&mut conn, &broken_v3).is_err());
    assert_eq!(current_schema_version(&conn)?, 2);

    let gapped = [Migration {
        version: 2,
        name: "gap",
        sql: "SELECT 1;",
    }];
    assert!(matches!(
        run_migrations_with(&mut conn, &gapped),
        Err(StorageError::InvalidMigrationSequence {
            expected: 1,
            found: 2
        })
    ));
    assert!(matches!(
        run_migrations_with(&mut conn, &v1),
        Err(StorageError::UnsupportedSchemaVersion {
            found: 2,
            max_supported: 1
        })
    ));
    Ok(())
}

#[test]
fn conversation_crud_metadata_updates_and_cascading_deletes() -> Result<(), Box<dyn Error>> {
    let mut db = Database::open_in_memory()?;
    let mut conv = make_conversation("conv-1", "Initial Title", 1_000)?;
    db.save_conversation(&conv)?;

    let mut assistant = make_message("msg-2", &conv.id, Role::Assistant, "KV reply", 1_200)?;
    assistant.reasoning_content = Some("Step-by-step chain".to_owned());
    assistant.metrics = Some(TokenMetrics {
        prompt_tokens: 42,
        completion_tokens: 19,
        tokens_per_second: 75.5,
        elapsed_ms: 251,
        ttft_ms: None,
    });
    let user = make_message("msg-1", &conv.id, Role::User, "Hello", 1_100)?;
    db.append_message(&user)?;
    db.append_message(&assistant)?;
    assert_eq!(db.count_messages()?, 2);

    conv.title = "Renamed Without Wiping Messages".to_owned();
    conv.updated_at_unix_ms = 1_500;
    db.save_conversation(&conv)?;

    let loaded = db
        .load_conversation(&conv.id)?
        .ok_or("expected conversation to exist")?;
    assert_eq!(loaded.title, "Renamed Without Wiping Messages");
    assert_eq!(loaded.params, conv.params);
    assert_eq!(loaded.messages, vec![user, assistant]);

    db.delete_conversation(&conv.id)?;
    assert!(db.load_conversation(&conv.id)?.is_none());
    assert_eq!(db.count_messages()?, 0);
    assert!(db.search_conversations("KV reply")?.is_empty());
    Ok(())
}

#[test]
fn message_ordering_respects_timestamp_and_insertion_ties() -> Result<(), Box<dyn Error>> {
    let mut db = Database::open_in_memory()?;
    let conv = make_conversation("conv-order", "Ordering", 1_000)?;
    db.save_conversation(&conv)?;

    let m_late = make_message("m-late", &conv.id, Role::Assistant, "fourth", 2_000)?;
    let m_tie_a = make_message("m-tie-a", &conv.id, Role::User, "second", 1_500)?;
    let m_tie_b = make_message("m-tie-b", &conv.id, Role::Assistant, "third", 1_500)?;
    let m_early = make_message("m-early", &conv.id, Role::System, "first", 1_000)?;

    db.append_message(&m_late)?;
    db.append_message(&m_tie_a)?;
    db.append_message(&m_tie_b)?;
    db.append_message(&m_early)?;

    let loaded = db
        .load_conversation(&conv.id)?
        .ok_or("missing conversation")?;
    let contents: Vec<&str> = loaded.messages.iter().map(|m| m.content.as_str()).collect();
    assert_eq!(contents, vec!["first", "second", "third", "fourth"]);
    assert_eq!(loaded.updated_at_unix_ms, 2_000);

    let orphan = make_message(
        "m-orphan",
        &ConversationId::new("does-not-exist")?,
        Role::User,
        "hi",
        3_000,
    )?;
    assert!(matches!(
        CoreError::from(db.append_message(&orphan).err().ok_or("expected error")?),
        CoreError::NotFound { .. }
    ));
    Ok(())
}

#[test]
fn model_registry_and_settings_persist_and_update() -> Result<(), Box<dyn Error>> {
    let mut db = Database::open_in_memory()?;
    let mut local = ModelDescriptor {
        id: "qwen-local".to_owned(),
        display_name: "Qwen Local".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: "/models/qwen2.5-7b-q4_k_m.gguf".to_owned(),
        gguf: Some(GgufMetadata {
            architecture: "qwen2".to_owned(),
            parameter_count: 7_615_616_512,
            quantization: "Q4_K_M".to_owned(),
            block_count: 28,
            context_length: 32_768,
            file_size_bytes: 4_683_073_536,
            kv_head_count: None,
            kv_key_length: None,
            kv_value_length: None,
        }),
        mmproj_path: None,
        supports_reasoning: true,
        supports_vision: false,
    };
    let remote = ModelDescriptor {
        id: "ollama-llama3".to_owned(),
        display_name: "Llama 3 Remote".to_owned(),
        backend: BackendKind::Ollama,
        location: "http://127.0.0.1:11434".to_owned(),
        gguf: None,
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: false,
    };

    db.upsert_model(&local)?;
    db.upsert_model(&remote)?;
    local.display_name = "Qwen 2.5 Updated".to_owned();
    db.upsert_model(&local)?;

    assert_eq!(db.get_model("qwen-local")?, Some(local.clone()));
    assert_eq!(db.list_models()?, vec![remote, local]);
    db.delete_model("ollama-llama3")?;
    assert_eq!(db.list_models()?.len(), 1);

    let prefs = UiPrefs {
        theme: "obsidian".to_owned(),
        font_size: 14,
        show_reasoning: true,
    };
    db.save_setting("ui.prefs", &prefs)?;
    assert_eq!(db.load_setting::<UiPrefs>("ui.prefs")?, Some(prefs));
    assert_eq!(db.list_settings()?.len(), 1);
    db.delete_setting("ui.prefs")?;
    assert_eq!(db.load_setting::<UiPrefs>("ui.prefs")?, None);
    Ok(())
}

#[test]
fn secure_delete_permissions_symlink_rejection_and_row_validation() -> Result<(), Box<dyn Error>> {
    use std::time::{SystemTime, UNIX_EPOCH};

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root =
        std::env::temp_dir().join(format!("yali-storage-sec-{}-{stamp}", std::process::id()));
    let app_dir = root.join("yali");
    let db_path = app_dir.join("yali.db");

    let db = Database::open(&db_path)?;
    assert!(db.secure_delete_enabled()?);
    drop(db);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let dir_mode = std::fs::metadata(&app_dir)?.permissions().mode() & 0o777;
        let db_mode = std::fs::metadata(&db_path)?.permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(db_mode, 0o600);

        std::fs::set_permissions(&db_path, std::fs::Permissions::from_mode(0o644))?;
        let reopened = Database::open(&db_path)?;
        assert!(reopened.secure_delete_enabled()?);
        let tightened_mode = std::fs::metadata(&db_path)?.permissions().mode() & 0o777;
        assert_eq!(tightened_mode, 0o600);

        let sym_path = app_dir.join("symlink.db");
        std::os::unix::fs::symlink(&db_path, &sym_path)?;
        assert!(Database::open(&sym_path).is_err());
        drop(reopened);
    }

    let raw_conn = rusqlite::Connection::open(&db_path)?;
    raw_conn.execute(
        "INSERT INTO conversations (
            id, title, model_id, system_prompt, temperature, top_p,
            min_p, repeat_penalty, max_tokens, context_length, seed,
            thinking_enabled, vision_enabled, created_at, updated_at
         ) VALUES ('bad-ctx', 'Bad', NULL, NULL, 0.7, 0.9, 0.05, 1.0, NULL, 9999999, NULL, 0, 1, 100, 100)",
        [],
    )?;
    drop(raw_conn);

    let check_db = Database::open(&db_path)?;
    let bad_id = ConversationId::new("bad-ctx")?;
    assert!(check_db.load_conversation(&bad_id).is_err());
    drop(check_db);

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
