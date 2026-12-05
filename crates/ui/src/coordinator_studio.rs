use std::path::{Path, PathBuf};

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use yali_core::{
    Conversation, ExportFormat, ImageAttachment, PendingAttachment, TextAttachment,
    export_conversation_json, export_conversation_markdown, infer_image_mime_type,
    sanitize_export_filename,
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
                let path = write_conversation_export(&conversation, format).await?;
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

async fn load_attachment_from_disk(path: &Path) -> Result<PendingAttachment, String> {
    let meta = tokio::fs::metadata(path)
        .await
        .map_err(|e| format!("Failed reading {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!(
            "Attachment path is not a regular file: {}",
            path.display()
        ));
    }
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("attachment")
        .to_owned();

    if infer_image_mime_type(&filename).is_some() {
        if meta.len() > MAX_IMAGE_ATTACHMENT_BYTES {
            return Err(format!(
                "Image {} exceeds 20 MiB Vision attachment limit.",
                filename
            ));
        }
        let bytes = tokio::fs::read(path)
            .await
            .map_err(|e| format!("Failed reading image {}: {e}", filename))?;
        let img = ImageAttachment::from_bytes(filename, &bytes).map_err(|e| e.to_string())?;
        return Ok(PendingAttachment::Image(img));
    }

    if meta.len() > MAX_TEXT_ATTACHMENT_BYTES {
        return Err(format!(
            "Code/text file {} exceeds 512 KiB snippet attachment limit.",
            filename
        ));
    }
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|e| format!("Failed reading {}: {e}", filename))?;
    let content = String::from_utf8(bytes).map_err(|_| {
        format!(
            "Unsupported binary file '{}' (attach UTF-8 code/text files or .png/.jpg/.webp images).",
            filename
        )
    })?;
    let txt = TextAttachment::from_utf8(filename, content).map_err(|e| e.to_string())?;
    Ok(PendingAttachment::Text(txt))
}

async fn write_conversation_export(
    conv: &Conversation,
    format: ExportFormat,
) -> Result<String, String> {
    let payload = match format {
        ExportFormat::Markdown => export_conversation_markdown(conv),
        ExportFormat::Json => export_conversation_json(conv).map_err(|e| e.to_string())?,
    };
    let dir = resolve_exports_dir();
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| format!("Failed creating exports directory {}: {e}", dir.display()))?;
    let filename = sanitize_export_filename(&conv.title, &conv.id, format);
    let out_path = dir.join(filename);
    tokio::fs::write(&out_path, payload.as_bytes())
        .await
        .map_err(|e| format!("Failed writing export {}: {e}", out_path.display()))?;
    Ok(out_path.to_string_lossy().into_owned())
}

fn resolve_exports_dir() -> PathBuf {
    if let Ok(override_dir) = std::env::var("YALI_EXPORTS_DIR")
        && !override_dir.trim().is_empty()
    {
        return PathBuf::from(override_dir);
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        return Path::new(&xdg).join("yali").join("exports");
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return if cfg!(target_os = "macos") {
            Path::new(&home).join("Library/Application Support/yali/exports")
        } else {
            Path::new(&home).join(".local/share/yali/exports")
        };
    }
    PathBuf::from("./exports")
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
