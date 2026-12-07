#![allow(clippy::too_many_lines)]

use std::error::Error;

use rusqlite::Connection;
use yali_core::{
    BackendKind, ChatMessage, Conversation, ConversationId, CoreError, GenerationParams,
    ImageAttachment, MessageId, ModelDescriptor, Role, SamplingProfile, SystemPromptPreset,
};
use yali_storage::{
    LATEST_SCHEMA_VERSION, MIGRATIONS, SqliteRepository, StorageError, run_migrations,
    run_migrations_with,
};

#[test]
fn v2_database_migrates_to_v3_preserving_rows_and_seeding_builtins() -> Result<(), Box<dyn Error>> {
    let mut conn = Connection::open_in_memory()?;
    assert_eq!(run_migrations_with(&mut conn, &MIGRATIONS[..2])?, 2);

    conn.execute(
        "INSERT INTO conversations (
            id, title, model_id, system_prompt, temperature, top_p, max_tokens, context_length, created_at, updated_at
         ) VALUES ('legacy-c1', 'Legacy Chat', 'legacy-m1', 'Be terse', 0.5, 0.9, 512, 4096, 100, 200)",
        [],
    )?;
    conn.execute(
        "INSERT INTO messages (
            id, conversation_id, role, content, created_at
         ) VALUES ('legacy-msg-1', 'legacy-c1', 'user', 'Legacy question', 150)",
        [],
    )?;
    conn.execute(
        "INSERT INTO models (
            id, display_name, backend, location, supports_reasoning
         ) VALUES ('legacy-m1', 'Legacy Model', 'ollama', 'http://127.0.0.1:11434', 0)",
        [],
    )?;

    assert_eq!(run_migrations(&mut conn)?, LATEST_SCHEMA_VERSION);
    assert_eq!(LATEST_SCHEMA_VERSION, 7);

    let (min_p, repeat_penalty, seed, thinking, vision_enabled, flash_attn, kv_quant): (
        f32,
        f32,
        Option<i64>,
        i64,
        i64,
        i64,
        String,
    ) = conn.query_row(
        "SELECT min_p, repeat_penalty, seed, thinking_enabled, vision_enabled, flash_attention, kv_cache_quant
         FROM conversations WHERE id = 'legacy-c1'",
        [],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        },
    )?;
    assert!((min_p - 0.05).abs() < 1e-6);
    assert!((repeat_penalty - 1.0).abs() < 1e-6);
    assert_eq!(seed, None);
    assert_eq!(thinking, 0);
    assert_eq!(vision_enabled, 1);
    assert_eq!(flash_attn, 1);
    assert_eq!(kv_quant, "f16");

    let (mmproj, vision): (Option<String>, i64) = conn.query_row(
        "SELECT mmproj_path, supports_vision FROM models WHERE id = 'legacy-m1'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert_eq!((mmproj, vision), (None, 0));

    let preset_count: i64 =
        conn.query_row("SELECT COUNT(*) FROM system_prompt_presets", [], |r| {
            r.get(0)
        })?;
    let profile_count: i64 =
        conn.query_row("SELECT COUNT(*) FROM sampling_profiles", [], |r| r.get(0))?;
    assert!(preset_count >= 3);
    assert_eq!(profile_count, 3);
    Ok(())
}

#[tokio::test]
async fn fork_truncate_and_multimodal_messages_persist_and_clean_fts() -> Result<(), Box<dyn Error>>
{
    let repo = SqliteRepository::open_in_memory()?;
    let conv_id = ConversationId::new("conv-main")?;
    let img = ImageAttachment::from_bytes("arch.png", &[137, 80, 78, 71])?;

    let conv = Conversation {
        id: conv_id.clone(),
        title: "Vision Architecture".to_owned(),
        model_id: Some("qwen2.5-vl".to_owned()),
        params: GenerationParams {
            temperature: 0.2,
            top_p: 0.9,
            min_p: 0.05,
            repeat_penalty: 1.08,
            max_tokens: Some(4096),
            context_length: 16384,
            seed: Some(777),
            system_prompt: Some("Inspect diagrams carefully.".to_owned()),
            thinking_enabled: true,
            vision_enabled: true,
            ..GenerationParams::default()
        },
        messages: vec![
            ChatMessage {
                id: MessageId::new("m1")?,
                conversation_id: conv_id.clone(),
                role: Role::User,
                content: "Explain layer 1".to_owned(),
                images: vec![img.clone()],
                reasoning_content: None,
                metrics: None,
                created_at_unix_ms: 1_000,
                parent_id: None,
                model_label: None,
            },
            ChatMessage {
                id: MessageId::new("m2")?,
                conversation_id: conv_id.clone(),
                role: Role::Assistant,
                content: "Layer 1 handles attention.".to_owned(),
                images: Vec::new(),
                reasoning_content: None,
                metrics: None,
                created_at_unix_ms: 1_100,
                parent_id: None,
                model_label: None,
            },
            ChatMessage {
                id: MessageId::new("m3")?,
                conversation_id: conv_id.clone(),
                role: Role::User,
                content: "UniqueDiscardedBranchToken".to_owned(),
                images: Vec::new(),
                reasoning_content: None,
                metrics: None,
                created_at_unix_ms: 1_200,
                parent_id: None,
                model_label: None,
            },
        ],
        active_leaf_id: None,
        created_at_unix_ms: 1_000,
        updated_at_unix_ms: 1_200,
    };
    repo.save_conversation(&conv).await?;

    let model = ModelDescriptor {
        id: "qwen2.5-vl".to_owned(),
        display_name: "Qwen 2.5 VL".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: "/models/qwen2.5-vl-q4.gguf".to_owned(),
        gguf: None,
        mmproj_path: Some("/models/mmproj-qwen2.5-vl-f16.gguf".to_owned()),
        supports_reasoning: false,
        supports_vision: true,
    };
    repo.upsert_model(&model).await?;
    assert_eq!(repo.get_model("qwen2.5-vl").await?, Some(model));

    let forked = repo
        .fork_conversation(
            &conv_id,
            &MessageId::new("m2")?,
            ConversationId::new("conv-fork-1")?,
            None,
            2_000,
        )
        .await?;
    assert_eq!(forked.messages.len(), 2);
    assert_eq!(forked.messages[0].images, vec![img]);
    assert_eq!(forked.params.seed, Some(777));

    let deleted = repo
        .truncate_messages_from(&conv_id, &MessageId::new("m3")?, true)
        .await?;
    assert_eq!(deleted, 1);
    let reloaded = repo
        .load_conversation(&conv_id)
        .await?
        .ok_or("missing main conversation")?;
    assert_eq!(reloaded.messages.len(), 2);
    assert!(
        repo.search_conversations("UniqueDiscardedBranchToken")
            .await?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn presets_and_sampling_profiles_persist_and_protect_builtins() -> Result<(), Box<dyn Error>>
{
    let repo = SqliteRepository::open_in_memory()?;

    let profiles = repo.list_sampling_profiles().await?;
    let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
    assert!(names.contains(&"Coding - Precise"));
    assert!(names.contains(&"Reasoning"));
    assert!(names.contains(&"Creative"));
    assert!(matches!(
        repo.delete_sampling_profile("builtin-coding-precise").await,
        Err(StorageError::Core(CoreError::Validation(_)))
    ));

    let custom_profile = SamplingProfile {
        id: "user-low-temp".to_owned(),
        name: "Deterministic Seed 42".to_owned(),
        temperature: 0.0,
        top_p: 1.0,
        min_p: 0.02,
        repeat_penalty: 1.02,
        max_tokens: Some(1024),
        ctx_size: 8192,
        seed: Some(42),
        is_builtin: false,
        updated_at_unix_ms: 5_000,
    };
    repo.upsert_sampling_profile(&custom_profile).await?;
    assert_eq!(repo.list_sampling_profiles().await?.len(), 4);
    repo.delete_sampling_profile("user-low-temp").await?;
    assert_eq!(repo.list_sampling_profiles().await?.len(), 3);

    assert!(matches!(
        repo.delete_prompt_preset("builtin-prompt-coding").await,
        Err(StorageError::Core(CoreError::Validation(_)))
    ));
    let custom_preset = SystemPromptPreset {
        id: "user-preset-1".to_owned(),
        name: "Shader Reviewer".to_owned(),
        content: "Audit WGSL compute shaders for bank conflicts.".to_owned(),
        is_builtin: false,
        updated_at_unix_ms: 6_000,
    };
    repo.upsert_prompt_preset(&custom_preset).await?;
    assert!(
        repo.list_prompt_presets()
            .await?
            .iter()
            .any(|p| p.id == "user-preset-1")
    );
    repo.delete_prompt_preset("user-preset-1").await?;
    assert!(
        !repo
            .list_prompt_presets()
            .await?
            .iter()
            .any(|p| p.id == "user-preset-1")
    );
    Ok(())
}

#[tokio::test]
async fn lifecycle_settings_and_model_capabilities_roundtrip() -> Result<(), Box<dyn Error>> {
    let repo = SqliteRepository::open_in_memory()?;

    assert!(!repo.load_auto_load_last_model().await?);
    assert!(repo.load_eject_model_on_exit().await?);
    assert_eq!(repo.load_last_used_model_id().await?, None);

    repo.save_auto_load_last_model(true).await?;
    repo.save_eject_model_on_exit(false).await?;
    repo.save_last_used_model_id(Some("  qwen3-8b-q4  "))
        .await?;
    assert!(repo.load_auto_load_last_model().await?);
    assert!(!repo.load_eject_model_on_exit().await?);
    assert_eq!(
        repo.load_last_used_model_id().await?.as_deref(),
        Some("qwen3-8b-q4")
    );

    repo.save_last_used_model_id(Some("   ")).await?;
    assert_eq!(repo.load_last_used_model_id().await?, None);

    let mut model = ModelDescriptor {
        id: "qwen2.5-vl-7b".to_owned(),
        display_name: "Qwen 2.5 VL 7B".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: "/models/qwen2.5-vl-7b.gguf".to_owned(),
        gguf: None,
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: false,
    };
    repo.upsert_model(&model).await?;

    model.supports_reasoning = true;
    model.supports_vision = true;
    model.mmproj_path = Some("/models/mmproj-qwen2.5-vl-f16.gguf".to_owned());
    repo.upsert_model(&model).await?;

    let updated = repo.get_model("qwen2.5-vl-7b").await?.ok_or("missing")?;
    assert!(updated.supports_reasoning);
    assert!(updated.supports_vision);
    assert_eq!(
        updated.mmproj_path.as_deref(),
        Some("/models/mmproj-qwen2.5-vl-f16.gguf")
    );

    model.mmproj_path = None;
    model.supports_vision = false;
    repo.upsert_model(&model).await?;
    let cleared = repo.get_model("qwen2.5-vl-7b").await?.ok_or("missing")?;
    assert!(cleared.supports_reasoning);
    assert!(!cleared.supports_vision);
    assert_eq!(cleared.mmproj_path, None);
    Ok(())
}
