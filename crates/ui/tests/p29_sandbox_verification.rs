use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use yali::coordinator::CoordinatorHandle;
use yali::message::{CoordinatorCommand, UiMessage};
use yali_backend::{BackendConfig, LlamaServerConfig, UnifiedInferenceProvider};
use yali_core::{
    AppCommand, BackendKind, ChatMessage, Conversation, ConversationId, GenerationParams,
    InferenceProvider, MessageId, ModelDescriptor, RequestId, Role, StreamEvent, TokenMetrics,
};
use yali_hardware::parse_gguf_file;
use yali_storage::{Database, LATEST_SCHEMA_VERSION, SqliteRepository};

fn sandbox_root() -> anyhow::Result<PathBuf> {
    if let Ok(explicit) = std::env::var("YALI_P29_SANDBOX_DIR")
        && !explicit.trim().is_empty()
    {
        let dir = PathBuf::from(explicit);
        fs::create_dir_all(&dir)?;
        return Ok(dir);
    }
    let dir = std::env::temp_dir().join(format!("yali_p29_verify_ci_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn seed_branched_conversation(db: &mut Database, cid: &ConversationId) -> anyhow::Result<()> {
    let m1 = MessageId::new("m1")?;
    let m2 = MessageId::new("m2")?;
    let m3 = MessageId::new("m3")?;
    let m4 = MessageId::new("m4")?;
    let conv = Conversation {
        id: cid.clone(),
        title: "Kiểm thử phân nhánh".to_owned(),
        model_id: Some("gemma-3-1b".to_owned()),
        params: GenerationParams {
            temperature: 0.2,
            max_tokens: Some(48),
            ..GenerationParams::default()
        },
        messages: vec![
            mk_msg(&m1, cid, None, Role::User, "Xin chào buổi sáng", 100),
            mk_msg(
                &m2,
                cid,
                Some(&m1),
                Role::Assistant,
                "Nhánh đầu tiên về hệ điều hành Linux",
                200,
            ),
            mk_msg(&m3, cid, Some(&m2), Role::User, "Chi tiết nhân Linux", 300),
            mk_msg(
                &m4,
                cid,
                Some(&m3),
                Role::Assistant,
                "Nhân Linux quản lý bộ nhớ ảo",
                400,
            ),
        ],
        active_leaf_id: Some(m4),
        created_at_unix_ms: 100,
        updated_at_unix_ms: 400,
    };
    db.save_conversation(&conv)?;
    Ok(())
}

fn mk_msg(
    id: &MessageId,
    cid: &ConversationId,
    parent: Option<&MessageId>,
    role: Role,
    content: &str,
    ts: i64,
) -> ChatMessage {
    ChatMessage {
        id: id.clone(),
        conversation_id: cid.clone(),
        parent_id: parent.cloned(),
        role,
        content: content.to_owned(),
        images: Vec::new(),
        reasoning_content: None,
        model_label: (role == Role::Assistant).then(|| "Gemma 3 1B (Q4_K_M)".to_owned()),
        metrics: None,
        created_at_unix_ms: ts,
    }
}

fn verify_branch_switching_and_fts(db_path: &Path) -> anyhow::Result<()> {
    let mut db = Database::open(db_path)?;
    assert_eq!(db.schema_version()?, LATEST_SCHEMA_VERSION);
    let cid = ConversationId::new("c-p29")?;
    seed_branched_conversation(&mut db, &cid)?;

    let regen = ChatMessage {
        id: MessageId::new("m2-regen")?,
        conversation_id: cid.clone(),
        parent_id: Some(MessageId::new("m1")?),
        role: Role::Assistant,
        content: "Phiên bản tái tạo về trình biên dịch Rust".to_owned(),
        images: Vec::new(),
        reasoning_content: None,
        model_label: Some("Qwen3-0.6B (Q8_0)".to_owned()),
        metrics: Some(TokenMetrics {
            prompt_tokens: 12,
            completion_tokens: 19,
            tokens_per_second: 112.0,
            elapsed_ms: 170,
            ttft_ms: Some(41),
        }),
        created_at_unix_ms: 500,
    };
    db.append_message(&regen)?;
    db.set_active_leaf(&cid, Some(&regen.id))?;

    let mut loaded = db
        .load_conversation(&cid)?
        .ok_or_else(|| anyhow::anyhow!("missing conversation"))?;
    assert_eq!(loaded.active_branch().len(), 2);
    assert_eq!(
        loaded.sibling_nav(&regen.id).map(|n| (n.index, n.total)),
        Some((1, 2))
    );
    assert_eq!(
        loaded.select_branch(&MessageId::new("m2")?, None),
        Some(MessageId::new("m4")?)
    );
    assert_eq!(loaded.active_branch().len(), 4);
    assert_eq!(db.search_conversations("bo nho ao")?.len(), 1);
    assert_eq!(db.search_conversations("trinh bien dich rust")?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn p29_branching_and_optional_live_inference() -> anyhow::Result<()> {
    let root = sandbox_root()?;
    let db_path = root.join("yali-p29-sandbox.db");
    let _ = fs::remove_file(&db_path);
    verify_branch_switching_and_fts(&db_path)?;

    if std::env::var("YALI_P29_LIVE_LLAMA").as_deref() == Ok("1") {
        verify_live_gguf_attribution_and_ttft(&db_path).await?;
    }
    if std::env::var("YALI_P29_SANDBOX_DIR").is_err() {
        let _ = fs::remove_dir_all(&root);
    }
    Ok(())
}

async fn verify_live_gguf_attribution_and_ttft(db_path: &Path) -> anyhow::Result<()> {
    let llama_bin =
        PathBuf::from(std::env::var("YALI_P29_LLAMA_BIN").map_err(|_| {
            anyhow::anyhow!("YALI_P29_LLAMA_BIN required when YALI_P29_LIVE_LLAMA=1")
        })?);
    let model_path =
        PathBuf::from(std::env::var("YALI_P29_MODEL_PATH").map_err(|_| {
            anyhow::anyhow!("YALI_P29_MODEL_PATH required when YALI_P29_LIVE_LLAMA=1")
        })?);
    let gguf = parse_gguf_file(&model_path)?;
    let repo = SqliteRepository::connect(db_path).await?;
    let model = ModelDescriptor {
        id: "gemma-3-1b".to_owned(),
        display_name: "Gemma 3 1B".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: model_path.display().to_string(),
        gguf: Some(gguf),
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: false,
    };
    repo.upsert_model(&model).await?;

    let provider = Arc::new(UnifiedInferenceProvider::new(BackendConfig {
        default_kind: BackendKind::LlamaServerLocal,
        llama_server: LlamaServerConfig {
            binary_path: llama_bin,
            startup_timeout: Duration::from_secs(45),
            ..LlamaServerConfig::default()
        },
        ..BackendConfig::default()
    })?);
    let dyn_provider: Arc<dyn InferenceProvider> = Arc::clone(&provider) as _;
    let mut handle = CoordinatorHandle::spawn_headless(repo.clone(), dyn_provider).await?;
    let cid = ConversationId::new("c-p29")?;
    handle
        .cmd_tx
        .send(CoordinatorCommand::Core(AppCommand::SendMessage {
            request_id: RequestId::new(29),
            conversation_id: cid.clone(),
            model_id: model.id,
            content: "Reply with the single word: OK".to_owned(),
        }))?;
    let completed = wait_for_turn_completion(&mut handle).await?;
    provider.shutdown().await?;
    assert!(completed, "live llama-server turn did not complete");
    assert_persisted_live_attribution(&repo, &cid).await
}

async fn wait_for_turn_completion(handle: &mut CoordinatorHandle) -> anyhow::Result<bool> {
    Ok(tokio::time::timeout(Duration::from_secs(60), async {
        while let Some(msg) = handle.events_rx.next().await {
            if matches!(
                msg,
                UiMessage::Stream(StreamEvent::Completed { .. })
                    | UiMessage::StreamBatch {
                        event: StreamEvent::Completed { .. },
                        ..
                    }
            ) {
                return true;
            }
        }
        false
    })
    .await?)
}

async fn assert_persisted_live_attribution(
    repo: &SqliteRepository,
    cid: &ConversationId,
) -> anyhow::Result<()> {
    let persisted = repo
        .load_conversation(cid)
        .await?
        .ok_or_else(|| anyhow::anyhow!("missing persisted conversation"))?;
    let last = persisted
        .active_branch()
        .last()
        .copied()
        .ok_or_else(|| anyhow::anyhow!("missing persisted assistant reply"))?;
    assert_eq!(last.role, Role::Assistant);
    assert_eq!(last.model_label.as_deref(), Some("Gemma 3 1B (Q8_0)"));
    let ttft = last.metrics.as_ref().and_then(|m| m.ttft_ms);
    assert!(ttft.is_some(), "expected non-None ttft_ms in SQLite");
    eprintln!(
        "[P29 LIVE SANDBOX]: model_label={:?} ttft_ms={:?} tps={:?} reply={:?}",
        last.model_label,
        ttft,
        last.metrics.as_ref().map(|m| m.tokens_per_second),
        last.content.trim()
    );
    Ok(())
}
