use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::sync::mpsc;
use yali_core::{
    BackendKind, ChatMessage, Conversation, ConversationId, GenerationParams, ImageAttachment,
    MAX_ATTACHMENTS_PER_TURN, MessageId, ModelDescriptor, PendingAttachment, Role,
};
use yali_storage::SqliteRepository;

use crate::coordinator_clipboard::{MAX_CLIPBOARD_IMAGE_BYTES, detect_clipboard_image_spec};
use crate::coordinator_resync::resync_registered_models;
use crate::coordinator_scan::scan_and_import_folder;
use crate::message::{ActiveView, CoordinatorCommand, CoordinatorEvent, UiMessage};
use crate::state::AppState;
use crate::title_summary::{is_default_chat_title, summarize_title};

fn unique_temp_dir(tag: &str) -> anyhow::Result<PathBuf> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let dir = std::env::temp_dir().join(format!("yali_p25_{tag}_{}_{stamp}", std::process::id()));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn write_kv_str(buf: &mut Vec<u8>, key: &str, val: &str) {
    buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
    buf.extend_from_slice(key.as_bytes());
    buf.extend_from_slice(&8_u32.to_le_bytes());
    buf.extend_from_slice(&(val.len() as u64).to_le_bytes());
    buf.extend_from_slice(val.as_bytes());
}

fn write_kv_u32(buf: &mut Vec<u8>, key: &str, val: u32) {
    buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
    buf.extend_from_slice(key.as_bytes());
    buf.extend_from_slice(&4_u32.to_le_bytes());
    buf.extend_from_slice(&val.to_le_bytes());
}

fn write_kv_bool(buf: &mut Vec<u8>, key: &str, val: bool) {
    buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
    buf.extend_from_slice(key.as_bytes());
    buf.extend_from_slice(&7_u32.to_le_bytes());
    buf.push(u8::from(val));
}

fn build_chat_gguf(arch: &str) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(b"GGUF");
    b.extend_from_slice(&3_u32.to_le_bytes());
    b.extend_from_slice(&0_u64.to_le_bytes());
    b.extend_from_slice(&4_u64.to_le_bytes());
    write_kv_str(&mut b, "general.architecture", arch);
    write_kv_u32(&mut b, &format!("{arch}.block_count"), 24);
    write_kv_u32(&mut b, &format!("{arch}.context_length"), 8192);
    write_kv_u32(&mut b, "general.file_type", 15);
    b
}

fn build_mmproj_gguf(has_vision: bool, has_audio: bool) -> Vec<u8> {
    let mut b = Vec::new();
    let kv_count = 3_u64 + u64::from(has_vision) + u64::from(has_audio);
    b.extend_from_slice(b"GGUF");
    b.extend_from_slice(&3_u32.to_le_bytes());
    b.extend_from_slice(&0_u64.to_le_bytes());
    b.extend_from_slice(&kv_count.to_le_bytes());
    write_kv_str(&mut b, "general.architecture", "clip");
    write_kv_str(&mut b, "general.type", "mmproj");
    write_kv_u32(&mut b, "general.file_type", 32);
    if has_vision {
        write_kv_bool(&mut b, "clip.has_vision_encoder", true);
    }
    if has_audio {
        write_kv_bool(&mut b, "clip.has_audio_encoder", true);
    }
    b
}

fn test_model(id: &str, supports_vision: bool, mmproj_path: Option<&str>) -> ModelDescriptor {
    ModelDescriptor {
        id: id.to_owned(),
        display_name: id.to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: format!("/tmp/{id}.gguf"),
        gguf: None,
        supports_vision,
        mmproj_path: mmproj_path.map(str::to_owned),
        supports_reasoning: false,
    }
}

#[test]
fn summarize_title_strips_markdown_newlines_and_respects_utf8_42_char_cap() {
    assert!(is_default_chat_title("New Chat"));
    assert!(is_default_chat_title("  new chat  "));
    assert!(!is_default_chat_title("Rust Lifetimes"));

    let md = "```rust\n## **Explain** [Rust lifetimes](https://doc.rust-lang.org) & `Pin<T>`\nMore details";
    let title = summarize_title(md);
    assert_eq!(title, "Explain Rust lifetimes & Pin<T>");
    assert!(title.chars().count() <= 42);

    let vn = "Hướng dẫn tối ưu hiệu năng truy vấn SQLite FTS5 hỗ trợ tiếng Việt có dấu đầy đủ";
    let vn_title = summarize_title(vn);
    assert!(vn_title.chars().count() <= 42);
    assert!(vn_title.ends_with('…'));

    let cjk = "这是一段非常非常非常长的中文标题测试字符串用于验证严格不超过四十二个字符并且不会发生UTF8切分崩溃";
    let cjk_title = summarize_title(cjk);
    assert!(cjk_title.chars().count() <= 42);
    assert!(cjk_title.ends_with('…'));
}

#[test]
fn clipboard_magic_byte_validation_and_paste_text_preservation() -> anyhow::Result<()> {
    let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2];
    let jpg = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
    let webp = b"RIFF\x24\x00\x00\x00WEBPextra";

    assert_eq!(
        detect_clipboard_image_spec(&png).map_err(anyhow::Error::msg)?,
        Some(("image/png", "clipboard-image.png"))
    );
    assert_eq!(
        detect_clipboard_image_spec(&jpg).map_err(anyhow::Error::msg)?,
        Some(("image/jpeg", "clipboard-image.jpg"))
    );
    assert_eq!(
        detect_clipboard_image_spec(webp).map_err(anyhow::Error::msg)?,
        Some(("image/webp", "clipboard-image.webp"))
    );
    assert_eq!(
        detect_clipboard_image_spec(b"plain text").map_err(anyhow::Error::msg)?,
        None
    );
    let oversized = vec![0_u8; MAX_CLIPBOARD_IMAGE_BYTES + 1];
    assert!(detect_clipboard_image_spec(&oversized).is_err());

    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut state = AppState::with_command_channel(tx);
    state.active_view = ActiveView::Chat;
    let _ = state.update(UiMessage::ClipboardTextRead(Some("hello world".to_owned())));
    assert_eq!(state.composer_content.text(), "hello world");
    assert!(rx.try_recv().is_err());

    let _ = state.update(UiMessage::ClipboardTextRead(None));
    assert!(matches!(
        rx.try_recv(),
        Ok(CoordinatorCommand::PasteClipboardImage)
    ));
    Ok(())
}

#[test]
fn clipboard_image_and_file_drop_enforce_vision_gate_and_limits() -> anyhow::Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut state = AppState::with_command_channel(tx);
    state.active_view = ActiveView::Chat;
    state.models.push(test_model("text-only", false, None));
    state.active_model_id = Some("text-only".to_owned());

    let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2];
    let img = ImageAttachment::from_bytes("clipboard-image.png", &png)?;
    let _ = state.update(UiMessage::Coordinator(
        CoordinatorEvent::ClipboardImageLoaded(img.clone()),
    ));
    assert!(state.studio.pending_attachments.is_empty());
    assert!(state.toast.is_some());

    state.models.push(test_model(
        "vision-ok",
        true,
        Some("/tmp/mmproj-vision.gguf"),
    ));
    state.active_model_id = Some("vision-ok".to_owned());
    state.studio.default_params.vision_enabled = true;
    for _ in 0..MAX_ATTACHMENTS_PER_TURN {
        let _ = state.update(UiMessage::Coordinator(
            CoordinatorEvent::ClipboardImageLoaded(img.clone()),
        ));
    }
    assert_eq!(
        state.studio.pending_attachments.len(),
        MAX_ATTACHMENTS_PER_TURN
    );
    assert!(matches!(
        state.studio.pending_attachments[0],
        PendingAttachment::Image(_)
    ));

    let _ = state.update(UiMessage::FileDropped(PathBuf::from("/tmp/sample.gguf")));
    assert_eq!(state.active_view, ActiveView::Library);
    let mut saw_gguf_drop = false;
    while let Ok(cmd) = rx.try_recv() {
        if matches!(cmd, CoordinatorCommand::HandleDroppedGguf { .. }) {
            saw_gguf_drop = true;
        }
    }
    assert!(saw_gguf_drop);
    Ok(())
}

#[test]
fn continue_response_appends_continuation_and_launches_stream() -> anyhow::Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut state = AppState::with_command_channel(tx);
    state.models.push(test_model("qwen3-8b", false, None));
    state.active_model_id = Some("qwen3-8b".to_owned());

    let conv_id = ConversationId::new("conv-1")?;
    let u1 = MessageId::new("m-u1")?;
    let a1 = MessageId::new("m-a1")?;
    state.conversations.push(Conversation {
        id: conv_id.clone(),
        title: "Rust Async".to_owned(),
        model_id: Some("qwen3-8b".to_owned()),
        params: GenerationParams::default(),
        messages: vec![
            ChatMessage {
                id: u1,
                conversation_id: conv_id.clone(),
                role: Role::User,
                content: "Explain futures".to_owned(),
                images: Vec::new(),
                reasoning_content: None,
                metrics: None,
                created_at_unix_ms: 100,
                parent_id: None,
                model_label: None,
            },
            ChatMessage {
                id: a1.clone(),
                conversation_id: conv_id.clone(),
                role: Role::Assistant,
                content: "A Rust future is a state machine that".to_owned(),
                images: Vec::new(),
                reasoning_content: None,
                metrics: None,
                created_at_unix_ms: 101,
                parent_id: None,
                model_label: None,
            },
        ],
        created_at_unix_ms: 100,
        updated_at_unix_ms: 101,
        active_leaf_id: None,
    });
    state.active_conversation_id = Some(conv_id);
    state.rebuild_active_entries();

    let _ = state.update(UiMessage::ContinueResponse(a1));
    assert!(state.is_streaming());
    assert_eq!(state.conversations[0].messages.len(), 4);
    assert_eq!(state.conversations[0].messages[2].role, Role::User);
    assert!(matches!(
        rx.try_recv(),
        Ok(CoordinatorCommand::StartChatStream { .. })
    ));
    Ok(())
}

#[tokio::test]
async fn resync_clears_stale_vision_flag_on_audio_only_asr_model() -> anyhow::Result<()> {
    let dir = unique_temp_dir("resync")?;
    let model_path = dir.join("Qwen3-ASR-1.7B-Q8_0.gguf");
    let audio_mmproj = dir.join("mmproj-Qwen3-ASR-1.7B-BF16.gguf");
    fs::write(&model_path, build_chat_gguf("qwen3"))?;
    fs::write(&audio_mmproj, build_mmproj_gguf(false, true))?;

    let repo = SqliteRepository::open_in_memory()?;
    let legacy = ModelDescriptor {
        id: "ggml-org/Qwen3-ASR-1.7B-GGUF:Q8_0".to_owned(),
        display_name: "Qwen3-ASR-1.7B-GGUF".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: model_path.to_string_lossy().into_owned(),
        gguf: None,
        supports_vision: true,
        mmproj_path: Some(audio_mmproj.to_string_lossy().into_owned()),
        supports_reasoning: true,
    };
    repo.upsert_model(&legacy).await?;

    let mut models = repo.list_models().await?;
    let mut offloads = HashMap::new();
    let report = resync_registered_models(&repo, &mut models, &mut offloads, None).await;
    assert_eq!(report.inspected, 1);
    assert_eq!(report.updated, 1);
    assert!(!models[0].supports_vision);
    assert!(!models[0].supports_reasoning);

    let persisted = repo.get_model(&legacy.id).await?;
    assert!(persisted.is_some_and(|m| !m.supports_vision && !m.supports_reasoning));
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn folder_scan_imports_valid_ggufs_pairs_vision_and_skips_dups_shards_mmproj()
-> anyhow::Result<()> {
    let dir = unique_temp_dir("scan")?;
    let sub = dir.join("nested").join("vl");
    fs::create_dir_all(&sub)?;

    fs::write(
        sub.join("Qwen3-VL-4B-Q4_K_M.gguf"),
        build_chat_gguf("qwen3"),
    )?;
    fs::write(
        sub.join("mmproj-Qwen3-VL-4B-BF16.gguf"),
        build_mmproj_gguf(true, false),
    )?;
    fs::write(
        dir.join("Llama-3-8B-00001-of-00002.gguf"),
        build_chat_gguf("llama"),
    )?;
    fs::write(
        dir.join("Llama-3-8B-00002-of-00002.gguf"),
        build_chat_gguf("llama"),
    )?;
    fs::write(dir.join("ggml-vocab-llama.gguf"), build_chat_gguf("llama"))?;

    let repo = SqliteRepository::open_in_memory()?;
    let mut offloads = HashMap::new();
    let first = scan_and_import_folder(&repo, &mut offloads, None, &dir, 4096)
        .await
        .map_err(anyhow::Error::msg)?;
    assert_eq!(first.imported, 2);
    assert_eq!(first.skipped_duplicates, 0);

    let models = repo.list_models().await?;
    assert_eq!(models.len(), 2);
    let vl = models.iter().find(|m| m.id.contains("Qwen3-VL"));
    assert!(vl.is_some_and(|m| m.is_vision_capable() && m.mmproj_path.is_some()));

    let second = scan_and_import_folder(&repo, &mut offloads, None, &dir, 4096)
        .await
        .map_err(anyhow::Error::msg)?;
    assert_eq!(second.imported, 0);
    assert_eq!(second.skipped_duplicates, 2);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}
