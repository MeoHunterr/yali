use std::error::Error;
use std::time::{SystemTime, UNIX_EPOCH};

use yali_core::{
    BackendKind, Conversation, ConversationId, GenerationParams, GgufMetadata,
    MAX_ATTACHMENTS_PER_TURN, ModelDescriptor, PendingAttachment, TextAttachment,
};

use crate::coordinator_bootstrap::resolve_startup_ctx_size;
use crate::coordinator_studio::load_attachment_from_disk;
use crate::message::{
    BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent, StudioSettings, ToastKind, UiMessage,
};
use crate::state::AppState;
use crate::state_dispatch::sanitize_copyable_url;

type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

#[test]
fn debug_formatting_redacts_all_secret_fields_across_ui_and_messages() {
    let settings = StudioSettings {
        openai_api_key: Some("sk-openai-secret-1".to_owned()),
        api_server_key: Some("sk-server-secret-2".to_owned()),
        ..StudioSettings::default()
    };
    let s_dbg = format!("{settings:?}");
    assert!(!s_dbg.contains("sk-openai-secret-1"));
    assert!(!s_dbg.contains("sk-server-secret-2"));

    let snap = BootstrapSnapshot {
        conversations: Vec::new(),
        models: Vec::new(),
        offload_plans: Vec::new(),
        mmproj_sizes: Vec::new(),
        hardware: None,
        settings,
        downloads: Vec::new(),
        hf_token: Some("hf_secret_token_3".to_owned()),
        llama_binary_available: true,
        prompt_presets: Vec::new(),
        sampling_profiles: Vec::new(),
        storage_warning: None,
    };
    assert!(!format!("{snap:?}").contains("hf_secret_token_3"));

    let cmd1 = CoordinatorCommand::SaveRemoteEndpoint {
        backend: BackendKind::OpenAiCompatible,
        base_url: "https://api.openai.com/v1".to_owned(),
        api_key: Some("sk-cmd-secret-4".to_owned()),
        explicit_model_id: None,
        supports_vision: false,
    };
    assert!(!format!("{cmd1:?}").contains("sk-cmd-secret-4"));

    let cmd2 = CoordinatorCommand::SaveHubSettings {
        hf_token: Some("hf_cmd_secret_5".to_owned()),
        default_models_dir: "./models".to_owned(),
    };
    assert!(!format!("{cmd2:?}").contains("hf_cmd_secret_5"));

    for msg in [
        UiMessage::RemoteApiKeyInputChanged("sk-ui-secret-6".to_owned()),
        UiMessage::HfTokenInputChanged("hf_ui_secret_7".to_owned()),
        UiMessage::ServerApiKeyInputChanged("sk-srv-secret-8".to_owned()),
    ] {
        let rendered = format!("{msg:?}");
        assert!(!rendered.contains("secret"));
        assert!(rendered.contains("<redacted>"));
    }

    let mut state = AppState::default();
    state.remote_api_key_input = "sk-state-secret-9".to_owned();
    state.hf_token_input = "hf_state_secret_10".to_owned();
    state.server.api_key_input = "sk-srvstate-secret-11".to_owned();
    let state_dbg = format!("{state:?}");
    assert!(!state_dbg.contains("secret"));
}

#[test]
fn markdown_link_sanitization_blocks_control_chars_and_non_http_schemes() {
    assert_eq!(
        sanitize_copyable_url("https://example.com/docs?q=1"),
        Some("https://example.com/docs?q=1".to_owned())
    );
    assert_eq!(
        sanitize_copyable_url("http://127.0.0.1:8080/test"),
        Some("http://127.0.0.1:8080/test".to_owned())
    );
    assert_eq!(sanitize_copyable_url("javascript:alert(1)"), None);
    assert_eq!(sanitize_copyable_url("file:///etc/passwd"), None);
    assert_eq!(sanitize_copyable_url("https://ok.com\nrm -rf /"), None);
    assert_eq!(sanitize_copyable_url("https://ok.com\r\nevil"), None);
    assert_eq!(sanitize_copyable_url("https://ok.com\u{009B}31m"), None);
    assert_eq!(sanitize_copyable_url("https://ok.com with space"), None);
    assert_eq!(sanitize_copyable_url("https://"), None);

    let mut state = AppState::default();
    let _ = state.update(UiMessage::MarkdownLinkClicked(
        "https://ok.com\nmalicious".to_owned(),
    ));
    let toast = state.toast.as_ref();
    assert!(matches!(toast.map(|t| t.kind), Some(ToastKind::Error)));
}

#[test]
fn attachment_turn_cap_blocks_ninth_attachment() -> TestResult {
    let mut state = AppState::default();
    for idx in 0..MAX_ATTACHMENTS_PER_TURN {
        let att =
            PendingAttachment::Text(TextAttachment::from_utf8(format!("f{idx}.txt"), "hello")?);
        let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::AttachmentLoaded(
            att,
        )));
    }
    assert_eq!(
        state.studio.pending_attachments.len(),
        MAX_ATTACHMENTS_PER_TURN
    );

    let extra = PendingAttachment::Text(TextAttachment::from_utf8("extra.txt", "blocked")?);
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::AttachmentLoaded(
        extra,
    )));
    assert_eq!(
        state.studio.pending_attachments.len(),
        MAX_ATTACHMENTS_PER_TURN
    );
    assert!(matches!(
        state.toast.as_ref().map(|t| t.kind),
        Some(ToastKind::Error)
    ));
    Ok(())
}

#[tokio::test]
async fn attachment_loader_validates_image_magic_bytes_and_bounded_reads() -> TestResult {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let dir = std::env::temp_dir().join(format!("yali-att-sec-{}-{stamp}", std::process::id()));
    tokio::fs::create_dir_all(&dir).await?;

    let fake_png = dir.join("spoofed.png");
    tokio::fs::write(&fake_png, b"#!/bin/sh\necho fake").await?;
    assert!(load_attachment_from_disk(&fake_png).await.is_err());

    let real_png = dir.join("valid.png");
    tokio::fs::write(
        &real_png,
        &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2],
    )
    .await?;
    let loaded = load_attachment_from_disk(&real_png).await?;
    assert!(loaded.is_image());

    let large_ok_txt = dir.join("book.txt");
    tokio::fs::write(&large_ok_txt, vec![b'x'; 1024 * 1024]).await?;
    assert!(load_attachment_from_disk(&large_ok_txt).await.is_ok());

    let too_big_txt = dir.join("huge.txt");
    let big_file = std::fs::File::create(&too_big_txt)?;
    big_file.set_len(32 * 1024 * 1024 + 1)?;
    drop(big_file);
    assert!(load_attachment_from_disk(&too_big_txt).await.is_err());

    let _ = tokio::fs::remove_dir_all(&dir).await;
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn desktop_entry_rejects_newlines_and_escapes_special_exec_chars() -> TestResult {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("yali-xdg-sec-{}-{stamp}", std::process::id()));

    assert!(
        crate::linux_desktop::ensure_xdg_integration_in(&root, "/opt/yali\nExec=evil").is_err()
    );
    assert!(crate::linux_desktop::ensure_xdg_integration_in(&root, "/opt/yali\revil").is_err());
    assert!(
        crate::linux_desktop::ensure_xdg_integration_in(&root, "/opt/yali\u{009B}evil").is_err()
    );

    let tricky = "/opt/my $dir/yali 100% \"v1\" `cmd`\\bin";
    let changed = crate::linux_desktop::ensure_xdg_integration_in(&root, tricky)?;
    assert!(changed);
    let desktop_path = root
        .join("applications")
        .join(format!("{}.desktop", crate::app_icon::APP_ID));
    let content = std::fs::read_to_string(&desktop_path)?;
    assert!(content.contains(r#"Exec="/opt/my \$dir/yali 100%% \"v1\" \`cmd\`\\bin""#));

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn startup_ctx_size_matches_default_or_conversation_clamped_to_gguf() -> TestResult {
    let model = ModelDescriptor {
        id: "gemma-3-1b".to_owned(),
        display_name: "Gemma 3 1B".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: "/models/gemma.gguf".to_owned(),
        gguf: Some(GgufMetadata {
            architecture: "gemma3".to_owned(),
            parameter_count: 1_000_000_000,
            quantization: "Q8_0".to_owned(),
            block_count: 26,
            context_length: 32_768,
            file_size_bytes: 1_000_000_000,
            kv_head_count: None,
            kv_key_length: None,
            kv_value_length: None,
        }),
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: false,
    };
    assert_eq!(resolve_startup_ctx_size(&model, &[]), 4096);

    let conv = Conversation {
        id: ConversationId::new("c1")?,
        title: "Custom".to_owned(),
        model_id: Some("gemma-3-1b".to_owned()),
        params: GenerationParams {
            context_length: 8192,
            ..GenerationParams::default()
        },
        messages: Vec::new(),
        active_leaf_id: None,
        created_at_unix_ms: 1,
        updated_at_unix_ms: 1,
    };
    assert_eq!(resolve_startup_ctx_size(&model, &[conv]), 8192);
    Ok(())
}

#[tokio::test]
async fn os_signal_graceful_shutdown_wakes_immediately_without_notify_lost_wakeup() -> TestResult {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use tokio::sync::{Notify, mpsc};

    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();
    let shutdown_done = Arc::new(Notify::new());
    let done_bg = Arc::clone(&shutdown_done);
    let worker = tokio::spawn(async move {
        if let Some(CoordinatorCommand::ShutdownForExit) = cmd_rx.recv().await {
            done_bg.notify_one();
        }
    });

    let started = Instant::now();
    crate::coordinator_bootstrap::trigger_graceful_shutdown(
        &cmd_tx,
        &shutdown_done,
        Duration::from_secs(5),
    )
    .await;
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "graceful shutdown notification was lost and stalled for {:?}",
        started.elapsed()
    );
    worker.await?;

    let (closed_tx, closed_rx) = mpsc::unbounded_channel();
    drop(closed_rx);
    let closed_started = Instant::now();
    crate::coordinator_bootstrap::trigger_graceful_shutdown(
        &closed_tx,
        &Notify::new(),
        Duration::from_secs(5),
    )
    .await;
    assert!(closed_started.elapsed() < Duration::from_millis(200));
    Ok(())
}

#[tokio::test]
async fn unopenable_db_path_surfaces_storage_warning_on_bootstrap() -> anyhow::Result<()> {
    let dir_as_db =
        std::env::temp_dir().join(format!("yali-unopenable-db-dir-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir_as_db);
    let (_repo, warning) =
        crate::coordinator_bootstrap::open_repository_at(Some(dir_as_db.clone()))
            .await
            .map_err(anyhow::Error::msg)?;
    let _ = std::fs::remove_dir_all(&dir_as_db);

    let msg = warning.ok_or_else(|| anyhow::anyhow!("expected storage_warning on fallback"))?;
    assert!(msg.contains("temporary memory"));

    let (mut state, _) = AppState::boot();
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Bootstrapped(
        Box::new(BootstrapSnapshot {
            conversations: Vec::new(),
            models: Vec::new(),
            offload_plans: Vec::new(),
            mmproj_sizes: Vec::new(),
            hardware: None,
            settings: StudioSettings::default(),
            downloads: Vec::new(),
            hf_token: None,
            llama_binary_available: true,
            prompt_presets: Vec::new(),
            sampling_profiles: Vec::new(),
            storage_warning: Some(msg.clone()),
        }),
    )));
    assert_eq!(state.storage_warning.as_deref(), Some(msg.as_str()));
    let toast = state
        .toast_for_active_view()
        .ok_or_else(|| anyhow::anyhow!("expected error toast on fallback"))?;
    assert_eq!(toast.kind, ToastKind::Error);
    assert!(toast.message.contains("temporary memory"));
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn linux_desktop_uses_xdg_cache_home_and_refuses_symlink_writes() -> anyhow::Result<()> {
    use std::path::PathBuf;

    let custom = crate::linux_desktop::resolve_cache_home_with(|k| match k {
        "XDG_CACHE_HOME" => Some("/tmp/custom-xdg-cache".to_owned()),
        "HOME" => Some("/home/ignored".to_owned()),
        _ => None,
    });
    assert_eq!(custom, Some(PathBuf::from("/tmp/custom-xdg-cache")));

    let fallback = crate::linux_desktop::resolve_cache_home_with(|k| match k {
        "XDG_CACHE_HOME" => Some("relative/cache".to_owned()),
        "HOME" => Some("/home/user".to_owned()),
        _ => None,
    });
    assert_eq!(fallback, Some(PathBuf::from("/home/user/.cache")));

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("yali-xdg-sym-{nanos}"));
    std::fs::create_dir_all(&root)?;
    let victim = root.join("victim.txt");
    let link = root.join("link.desktop");
    std::fs::write(&victim, b"intact")?;
    std::os::unix::fs::symlink(&victim, &link)?;

    assert!(crate::linux_desktop::write_if_changed(&link, b"overwrite").is_err());
    assert_eq!(std::fs::read(&victim)?, b"intact");
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
