use std::path::{Path, PathBuf};

use tokio::io::AsyncWriteExt;
use yali_core::{
    Conversation, ExportFormat, export_conversation_json, export_conversation_markdown,
    sanitize_export_filename,
};

pub(crate) async fn write_conversation_export_to_dir(
    conv: &Conversation,
    format: ExportFormat,
    dir: &Path,
) -> Result<String, String> {
    let payload = match format {
        ExportFormat::Markdown => export_conversation_markdown(conv),
        ExportFormat::Json => export_conversation_json(conv).map_err(|e| e.to_string())?,
    };
    prepare_private_export_dir(dir).await?;
    let filename = sanitize_export_filename(&conv.title, &conv.id, format);
    let out_path = dir.join(filename);
    write_private_export_file(&out_path, payload.as_bytes()).await?;
    Ok(out_path.to_string_lossy().into_owned())
}

async fn prepare_private_export_dir(dir: &Path) -> Result<(), String> {
    reject_symlink_dir(dir).await?;
    if let Some(parent) = dir.parent()
        && parent.file_name().and_then(|n| n.to_str()) == Some("yali")
    {
        reject_symlink_dir(parent).await?;
    }
    let mut builder = tokio::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder
        .create(dir)
        .await
        .map_err(|e| format!("Failed creating exports directory {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        set_dir_mode_0700_nofollow(dir).await?;
        if let Some(parent) = dir.parent()
            && parent.file_name().and_then(|n| n.to_str()) == Some("yali")
        {
            set_dir_mode_0700_nofollow(parent).await?;
        }
    }
    Ok(())
}

async fn reject_symlink_dir(dir: &Path) -> Result<(), String> {
    if let Ok(meta) = tokio::fs::symlink_metadata(dir).await
        && meta.file_type().is_symlink()
    {
        return Err(format!(
            "Refusing to write export into symlink directory {}",
            dir.display()
        ));
    }
    Ok(())
}

#[cfg(unix)]
async fn set_dir_mode_0700_nofollow(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let meta = tokio::fs::symlink_metadata(dir)
        .await
        .map_err(|e| format!("Failed inspecting directory {}: {e}", dir.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "Refusing to write export into symlink directory {}",
            dir.display()
        ));
    }
    let handle = tokio::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
        .await
        .map_err(|e| format!("Failed opening directory {}: {e}", dir.display()))?;
    handle
        .set_permissions(std::fs::Permissions::from_mode(0o700))
        .await
        .map_err(|e| format!("Failed setting 0700 permissions on {}: {e}", dir.display()))
}

async fn write_private_export_file(out_path: &Path, data: &[u8]) -> Result<(), String> {
    if let Ok(meta) = tokio::fs::symlink_metadata(out_path).await
        && meta.file_type().is_symlink()
    {
        return Err(format!(
            "Refusing to overwrite symlink export file {}",
            out_path.display()
        ));
    }
    let mut opts = tokio::fs::OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    let mut file = opts
        .open(out_path)
        .await
        .map_err(|e| format!("Failed opening export {}: {e}", out_path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .await
            .map_err(|e| {
                format!(
                    "Failed setting 0600 permissions on {}: {e}",
                    out_path.display()
                )
            })?;
    }
    file.write_all(data)
        .await
        .map_err(|e| format!("Failed writing export {}: {e}", out_path.display()))?;
    file.flush()
        .await
        .map_err(|e| format!("Failed flushing export {}: {e}", out_path.display()))?;
    Ok(())
}

pub(crate) fn resolve_exports_dir() -> PathBuf {
    resolve_exports_dir_with(
        cfg!(target_os = "windows"),
        cfg!(target_os = "macos"),
        |k| std::env::var(k).ok(),
    )
}

pub(crate) fn resolve_exports_dir_with(
    is_windows: bool,
    is_macos: bool,
    get_env: impl Fn(&str) -> Option<String>,
) -> PathBuf {
    if let Some(override_dir) = get_env("YALI_EXPORTS_DIR").filter(|v| !v.trim().is_empty()) {
        return PathBuf::from(override_dir);
    }
    crate::message_types::resolve_yali_data_dir_with(is_windows, is_macos, get_env)
        .map_or_else(|| PathBuf::from("./exports"), |root| root.join("exports"))
}
