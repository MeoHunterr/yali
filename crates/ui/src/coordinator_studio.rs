use std::path::{Path, PathBuf};

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use yali_core::{
    Conversation, ExportFormat, ImageAttachment, PendingAttachment, TextAttachment,
    export_conversation_json, export_conversation_markdown, has_valid_image_magic_bytes,
    infer_image_mime_type, sanitize_export_filename,
};

use crate::coordinator::CoordinatorWorker;
use crate::message::{CoordinatorCommand, CoordinatorEvent, UiMessage};

const MAX_TEXT_ATTACHMENT_BYTES: u64 = 512 * 1024;
const MAX_IMAGE_ATTACHMENT_BYTES: u64 = 20 * 1024 * 1024;

impl CoordinatorWorker {
    pub(crate) async fn execute_studio_command(
        &mut self,
        cmd: CoordinatorCommand,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        match cmd {
            CoordinatorCommand::SyncConversation(conv) => self
                .repo
                .sync_conversation_messages(&conv)
                .await
                .map_err(|e| e.to_string()),
            CoordinatorCommand::LoadAttachment { path } => {
                let attachment = load_attachment_from_disk(Path::new(&path)).await?;
                let _ = output
                    .send(UiMessage::Coordinator(CoordinatorEvent::AttachmentLoaded(
                        attachment,
                    )))
                    .await;
                Ok(())
            }
            CoordinatorCommand::ExportConversation {
                conversation,
                format,
            } => {
                let dir = resolve_exports_dir();
                let path = write_conversation_export_to_dir(&conversation, format, &dir).await?;
                let _ = output
                    .send(UiMessage::Coordinator(
                        CoordinatorEvent::ConversationExported { path, format },
                    ))
                    .await;
                Ok(())
            }
            other => self.execute_preset_command(other, output).await,
        }
    }

    async fn execute_preset_command(
        &mut self,
        cmd: CoordinatorCommand,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        match cmd {
            CoordinatorCommand::UpsertPromptPreset(preset) => {
                self.repo
                    .upsert_prompt_preset(&preset)
                    .await
                    .map_err(|e| e.to_string())?;
                self.emit_presets_updated(
                    format!("Saved system prompt preset '{}'", preset.name),
                    output,
                )
                .await
            }
            CoordinatorCommand::DeletePromptPreset(id) => {
                self.repo
                    .delete_prompt_preset(&id)
                    .await
                    .map_err(|e| e.to_string())?;
                self.emit_presets_updated("Deleted system prompt preset".to_owned(), output)
                    .await
            }
            CoordinatorCommand::UpsertSamplingProfile(profile) => {
                self.repo
                    .upsert_sampling_profile(&profile)
                    .await
                    .map_err(|e| e.to_string())?;
                self.emit_presets_updated(
                    format!("Saved sampling profile '{}'", profile.name),
                    output,
                )
                .await
            }
            CoordinatorCommand::DeleteSamplingProfile(id) => {
                self.repo
                    .delete_sampling_profile(&id)
                    .await
                    .map_err(|e| e.to_string())?;
                self.emit_presets_updated("Deleted sampling profile".to_owned(), output)
                    .await
            }
            _ => Ok(()),
        }
    }

    async fn emit_presets_updated(
        &self,
        notice: String,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let prompt_presets = self
            .repo
            .list_prompt_presets()
            .await
            .map_err(|e| e.to_string())?;
        let sampling_profiles = self
            .repo
            .list_sampling_profiles()
            .await
            .map_err(|e| e.to_string())?;
        let _ = output
            .send(UiMessage::Coordinator(CoordinatorEvent::PresetsUpdated {
                prompt_presets,
                sampling_profiles,
                notice,
            }))
            .await;
        Ok(())
    }
}

pub(crate) async fn load_attachment_from_disk(path: &Path) -> Result<PendingAttachment, String> {
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("attachment")
        .to_owned();
    let image_mime = infer_image_mime_type(&filename);
    let limit = if image_mime.is_some() {
        MAX_IMAGE_ATTACHMENT_BYTES
    } else {
        MAX_TEXT_ATTACHMENT_BYTES
    };
    let bytes = read_bounded_regular_file(path, limit, &filename, image_mime.is_some()).await?;

    if let Some(expected_mime) = image_mime {
        if !has_valid_image_magic_bytes(expected_mime, &bytes) {
            return Err(format!(
                "Image '{filename}' does not match a valid {expected_mime} file signature."
            ));
        }
        let img =
            tokio::task::spawn_blocking(move || ImageAttachment::from_bytes(filename, &bytes))
                .await
                .map_err(|e| format!("Image encoding task failed: {e}"))?
                .map_err(|e| e.to_string())?;
        return Ok(PendingAttachment::Image(img));
    }

    let content = String::from_utf8(bytes).map_err(|_| {
        format!(
            "Unsupported binary file '{}' (attach UTF-8 code/text files or .png/.jpg/.webp images).",
            filename
        )
    })?;
    let txt = TextAttachment::from_utf8(filename, content).map_err(|e| e.to_string())?;
    Ok(PendingAttachment::Text(txt))
}

async fn read_bounded_regular_file(
    path: &Path,
    limit: u64,
    filename: &str,
    is_image: bool,
) -> Result<Vec<u8>, String> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|e| format!("Failed reading {}: {e}", path.display()))?;
    let meta = file
        .metadata()
        .await
        .map_err(|e| format!("Failed inspecting {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!(
            "Attachment path is not a regular file: {}",
            path.display()
        ));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len().min(64 * 1024)).unwrap_or(0));
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .await
        .map_err(|e| format!("Failed reading {filename}: {e}"))?;
    if (bytes.len() as u64) > limit {
        return Err(if is_image {
            format!("Image {filename} exceeds 20 MiB Vision attachment limit.")
        } else {
            format!("Code/text file {filename} exceeds 512 KiB snippet attachment limit.")
        });
    }
    Ok(bytes)
}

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

fn resolve_exports_dir() -> PathBuf {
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

pub(crate) async fn detect_companion_mmproj(
    model_path: &Path,
    explicit: Option<&str>,
) -> Result<Option<String>, String> {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        let p = Path::new(raw);
        let meta = tokio::fs::metadata(p)
            .await
            .map_err(|e| format!("Companion mmproj file not found ({raw}): {e}"))?;
        if !meta.is_file() {
            return Err(format!(
                "Companion mmproj path is not a regular file: {raw}"
            ));
        }
        return Ok(Some(raw.to_owned()));
    }

    let Some(parent) = model_path.parent() else {
        return Ok(None);
    };
    let Ok(mut entries) = tokio::fs::read_dir(parent).await else {
        return Ok(None);
    };
    let mut candidates = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let p = entry.path();
        if p == model_path {
            continue;
        }
        let is_gguf = p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("gguf"));
        let is_mmproj = p
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.to_ascii_lowercase().contains("mmproj"));
        if is_gguf && is_mmproj && entry.metadata().await.is_ok_and(|m| m.is_file()) {
            candidates.push(p.to_string_lossy().into_owned());
        }
    }
    candidates.sort();
    Ok(candidates.into_iter().next())
}
