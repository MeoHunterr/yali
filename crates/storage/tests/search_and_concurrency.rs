use std::error::Error;
use std::sync::Arc;

use yali_core::{
    BackendKind, ChatMessage, Conversation, ConversationId, CoreError, GenerationParams, MessageId,
    ModelDescriptor, Role, StorageRepository,
};
use yali_storage::{LATEST_SCHEMA_VERSION, SqliteRepository};

fn build_conv(
    id: &str,
    title: &str,
    system_prompt: Option<&str>,
    updated_at: i64,
) -> Result<Conversation, CoreError> {
    Ok(Conversation {
        id: ConversationId::new(id)?,
        title: title.to_owned(),
        model_id: None,
        params: GenerationParams {
            system_prompt: system_prompt.map(str::to_owned),
            ..GenerationParams::default()
        },
        messages: Vec::new(),
        active_leaf_id: None,
        created_at_unix_ms: 1_000,
        updated_at_unix_ms: updated_at,
    })
}

#[tokio::test]
async fn search_queries_cover_fts_substrings_and_updates() -> Result<(), Box<dyn Error>> {
    let repo = SqliteRepository::open_in_memory()?;
    assert_eq!(repo.schema_version().await?, LATEST_SCHEMA_VERSION);

    let c1 = build_conv("c1", "Vulkan Offload Tuning", Some("GPU expert"), 1_000)?;
    let c2 = build_conv("c2", "C++ Bindings", None, 2_000)?;
    let c3 = build_conv("c3", "C Pointers Overview", None, 3_000)?;

    repo.save_conversation(&c1).await?;
    repo.save_conversation(&c2).await?;
    repo.save_conversation(&c3).await?;

    repo.append_message(&ChatMessage {
        id: MessageId::new("m1")?,
        conversation_id: c1.id.clone(),
        role: Role::Assistant,
        content: "Loaded qwen2.5-7b-q4_k_m.gguf with flash attention.".to_owned(),
        images: Vec::new(),
        reasoning_content: Some("Compute KV cache bandwidth budget.".to_owned()),
        metrics: None,
        created_at_unix_ms: 1_100,
        parent_id: None,
        model_label: None,
    })
    .await?;

    let by_prefix = repo.search_conversations("vulkan tun").await?;
    assert_eq!(by_prefix.len(), 1);
    assert_eq!(by_prefix[0].id, c1.id);

    let by_reasoning = repo.search_conversations("bandwidth budget").await?;
    assert_eq!(by_reasoning.len(), 1);
    assert_eq!(by_reasoning[0].id, c1.id);

    let by_system_prompt = repo.search_conversations("GPU expert").await?;
    assert_eq!(by_system_prompt.len(), 1);
    assert_eq!(by_system_prompt[0].id, c1.id);

    let by_midword = repo.search_conversations("attent").await?;
    assert_eq!(by_midword.len(), 1);
    assert_eq!(by_midword[0].id, c1.id);

    let by_filename = repo.search_conversations("q4_k_m.gguf").await?;
    assert_eq!(by_filename.len(), 1);
    assert_eq!(by_filename[0].id, c1.id);

    let cpp_only = repo.search_conversations("C++").await?;
    assert_eq!(cpp_only.len(), 1);
    assert_eq!(cpp_only[0].id, c2.id);

    let mut renamed = c2.clone();
    renamed.title = "Rust FFI Safety".to_owned();
    repo.save_conversation(&renamed).await?;
    assert!(repo.search_conversations("C++").await?.is_empty());
    assert_eq!(repo.search_conversations("Rust FFI").await?.len(), 1);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_async_calls_serialize_cleanly_on_memory_db() -> Result<(), Box<dyn Error>> {
    let repo = SqliteRepository::open_in_memory()?;
    let task_count = 24_usize;
    let msgs_per_task = 5_usize;

    let mut handles = Vec::with_capacity(task_count);
    for idx in 0..task_count {
        let cloned = repo.clone();
        handles.push(tokio::spawn(async move {
            let conv_id_str = format!("conv-{idx:02}");
            let conv = build_conv(
                &conv_id_str,
                &format!("Topic {idx} SharedKeyword"),
                None,
                1_000 + i64::try_from(idx).unwrap_or(0),
            )?;
            cloned.save_conversation(&conv).await?;

            for msg_idx in 0..msgs_per_task {
                let msg = ChatMessage {
                    id: MessageId::new(format!("msg-{idx:02}-{msg_idx}"))?,
                    conversation_id: conv.id.clone(),
                    role: if msg_idx % 2 == 0 {
                        Role::User
                    } else {
                        Role::Assistant
                    },
                    content: format!("payload {idx}:{msg_idx}"),
                    images: Vec::new(),
                    reasoning_content: None,
                    metrics: None,
                    created_at_unix_ms: 2_000 + i64::try_from(msg_idx).unwrap_or(0),
                    parent_id: None,
                    model_label: None,
                };
                cloned.append_message(&msg).await?;
            }

            cloned.save_setting(&format!("worker.{idx}"), &idx).await?;
            let _ = cloned.search_conversations("SharedKeyword").await?;
            Ok::<_, CoreError>(())
        }));
    }

    for handle in handles {
        handle.await.map_err(|e| e.to_string())??;
    }

    let all = repo.list_conversations().await?;
    assert_eq!(all.len(), task_count);
    for conv in &all {
        assert_eq!(conv.messages.len(), msgs_per_task);
    }
    let expected_messages = u64::try_from(task_count * msgs_per_task)?;
    assert_eq!(repo.count_messages().await?, expected_messages);
    assert_eq!(repo.list_settings().await?.len(), task_count);
    assert_eq!(repo.load_setting::<usize>("worker.0").await?, Some(0));
    Ok(())
}

fn exercise_dyn_trait(storage: &dyn StorageRepository) -> Result<(), CoreError> {
    let conv = build_conv("dyn-conv", "Trait Contract", None, 5_000)?;
    storage.save_conversation(&conv)?;
    storage.append_message(&ChatMessage {
        id: MessageId::new("dyn-msg-1")?,
        conversation_id: conv.id.clone(),
        role: Role::User,
        content: "via dyn trait".to_owned(),
        images: Vec::new(),
        reasoning_content: None,
        metrics: None,
        created_at_unix_ms: 5_100,
        parent_id: None,
        model_label: None,
    })?;

    let loaded = storage
        .load_conversation(&conv.id)?
        .ok_or_else(|| CoreError::Storage("expected conversation".to_owned()))?;
    assert_eq!(loaded.messages.len(), 1);
    assert_eq!(storage.list_conversations()?.len(), 1);

    let model = ModelDescriptor {
        id: "openai-gpt".to_owned(),
        display_name: "OpenAI Compatible".to_owned(),
        backend: BackendKind::OpenAiCompatible,
        location: "https://api.example.com/v1".to_owned(),
        gguf: None,
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: false,
    };
    storage.upsert_model(&model)?;
    assert_eq!(storage.list_models()?, vec![model]);

    storage.delete_conversation(&conv.id)?;
    assert!(storage.load_conversation(&conv.id)?.is_none());
    Ok(())
}

#[test]
fn storage_repository_trait_works_outside_tokio() -> Result<(), Box<dyn Error>> {
    let repo: Arc<dyn StorageRepository> = Arc::new(SqliteRepository::open_in_memory()?);
    exercise_dyn_trait(repo.as_ref())?;
    Ok(())
}

#[tokio::test]
async fn storage_repository_trait_works_on_current_thread_runtime() -> Result<(), Box<dyn Error>> {
    let repo: Arc<dyn StorageRepository> = Arc::new(SqliteRepository::open_in_memory()?);
    exercise_dyn_trait(repo.as_ref())?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn storage_repository_trait_works_on_multi_thread_runtime() -> Result<(), Box<dyn Error>> {
    let repo: Arc<dyn StorageRepository> = Arc::new(SqliteRepository::open_in_memory()?);
    exercise_dyn_trait(repo.as_ref())?;
    Ok(())
}
