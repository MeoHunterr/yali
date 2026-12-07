#[cfg(unix)]
use std::error::Error;
use std::path::PathBuf;
#[cfg(unix)]
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use yali_core::{Conversation, ConversationId, ExportFormat, GenerationParams};

use crate::coordinator_studio::resolve_exports_dir_with;
use crate::message_types::resolve_yali_data_dir_with;

#[cfg(unix)]
type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

#[cfg(unix)]
fn sample_export_conv(id: &str) -> Result<Conversation, Box<dyn Error + Send + Sync>> {
    Ok(Conversation {
        id: ConversationId::new(id)?,
        title: "Secret Chat".to_owned(),
        model_id: None,
        params: GenerationParams::default(),
        messages: Vec::new(),
        created_at_unix_ms: 1,
        updated_at_unix_ms: 1,
        active_leaf_id: None,
    })
}

#[cfg(unix)]
#[tokio::test]
async fn export_enforces_0700_dir_and_0600_file_permissions() -> TestResult {
    use std::os::unix::fs::PermissionsExt;

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("yali-exp-sec-{}-{stamp}", std::process::id()));
    let yali_parent = root.join("yali");
    let exports_dir = yali_parent.join("exports");
    std::fs::create_dir_all(&exports_dir)?;
    std::fs::set_permissions(&yali_parent, std::fs::Permissions::from_mode(0o755))?;
    std::fs::set_permissions(&exports_dir, std::fs::Permissions::from_mode(0o755))?;

    let conv = sample_export_conv("c-exp-1")?;
    crate::coordinator_studio::write_conversation_export_to_dir(
        &conv,
        ExportFormat::Markdown,
        &exports_dir,
    )
    .await?;

    let mode = |p: &std::path::Path| -> std::io::Result<u32> {
        Ok(std::fs::metadata(p)?.permissions().mode() & 0o777)
    };
    assert_eq!(mode(&yali_parent)?, 0o700);
    assert_eq!(mode(&exports_dir)?, 0o700);
    assert_eq!(mode(&exports_dir.join("secret-chat-c-exp-1.md"))?, 0o600);

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn export_rejects_symlink_dir_and_yali_parent_without_chmodding_target() -> TestResult {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("yali-exp-sym-{}-{stamp}", std::process::id()));
    let victim_dir = root.join("victim-dir");
    std::fs::create_dir_all(&victim_dir)?;
    std::fs::set_permissions(&victim_dir, std::fs::Permissions::from_mode(0o755))?;

    let conv = sample_export_conv("c-exp-2")?;
    let sym_exports = root.join("sym-exports");
    symlink(&victim_dir, &sym_exports)?;
    assert!(
        crate::coordinator_studio::write_conversation_export_to_dir(
            &conv,
            ExportFormat::Markdown,
            &sym_exports,
        )
        .await
        .is_err()
    );
    assert_eq!(
        std::fs::metadata(&victim_dir)?.permissions().mode() & 0o777,
        0o755
    );

    let sym_yali = root.join("wrap").join("yali");
    std::fs::create_dir_all(root.join("wrap"))?;
    symlink(&victim_dir, &sym_yali)?;
    assert!(
        crate::coordinator_studio::write_conversation_export_to_dir(
            &conv,
            ExportFormat::Markdown,
            &sym_yali.join("exports"),
        )
        .await
        .is_err()
    );
    assert_eq!(
        std::fs::metadata(&victim_dir)?.permissions().mode() & 0o777,
        0o755
    );

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn resolve_exports_dir_supports_windows_localappdata_and_userprofile_fallback() {
    let win_local = resolve_exports_dir_with(true, false, |k| match k {
        "LOCALAPPDATA" => Some("C:\\Users\\alice\\AppData\\Local".to_owned()),
        "USERPROFILE" => Some("C:\\Users\\alice".to_owned()),
        _ => None,
    });
    assert_eq!(
        win_local,
        PathBuf::from("C:\\Users\\alice\\AppData\\Local")
            .join("yali")
            .join("exports")
    );

    let win_profile = resolve_exports_dir_with(true, false, |k| match k {
        "LOCALAPPDATA" => Some("   ".to_owned()),
        "USERPROFILE" => Some("C:\\Users\\alice".to_owned()),
        "HOME" => Some("/c/Users/alice".to_owned()),
        _ => None,
    });
    assert_eq!(
        win_profile,
        PathBuf::from("C:\\Users\\alice")
            .join("AppData")
            .join("Local")
            .join("yali")
            .join("exports")
    );

    let win_data = resolve_yali_data_dir_with(true, false, |k| match k {
        "USERPROFILE" => Some("C:\\Users\\bob".to_owned()),
        _ => None,
    });
    assert_eq!(
        win_data,
        Some(
            PathBuf::from("C:\\Users\\bob")
                .join("AppData")
                .join("Local")
                .join("yali")
        )
    );

    let mac_dir = resolve_exports_dir_with(false, true, |k| match k {
        "HOME" => Some("/Users/alice".to_owned()),
        _ => None,
    });
    assert_eq!(
        mac_dir,
        PathBuf::from("/Users/alice")
            .join("Library")
            .join("Application Support")
            .join("yali")
            .join("exports")
    );
}
