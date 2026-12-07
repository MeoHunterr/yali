use std::io::Read;
use std::path::Path;

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use yali_core::{
    ImageAttachment, PendingAttachment, TextAttachment, has_valid_image_magic_bytes,
    infer_image_mime_type,
};
use yali_storage::{extract_pdf_text, has_pdf_magic_header};

use crate::coordinator::CoordinatorWorker;
#[cfg(test)]
pub(crate) use crate::coordinator_export::resolve_exports_dir_with;
pub(crate) use crate::coordinator_export::{resolve_exports_dir, write_conversation_export_to_dir};
use crate::message::{CoordinatorCommand, CoordinatorEvent, UiMessage};

const MAX_DOC_ATTACHMENT_BYTES: u64 = 32 * 1024 * 1024;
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
            CoordinatorCommand::SetActiveLeaf {
                conversation_id,
                active_leaf_id,
            } => self
                .repo
                .set_active_leaf(&conversation_id, active_leaf_id)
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
    let owned_path = path.to_path_buf();
    tokio::task::spawn_blocking(move || load_attachment_from_disk_sync(&owned_path))
        .await
        .map_err(|e| format!("Attachment loading task failed: {e}"))?
}

fn load_attachment_from_disk_sync(path: &Path) -> Result<PendingAttachment, String> {
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("attachment")
        .to_owned();
    let image_mime = infer_image_mime_type(&filename);
    let is_pdf = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    let limit = if image_mime.is_some() {
        MAX_IMAGE_ATTACHMENT_BYTES
    } else {
        MAX_DOC_ATTACHMENT_BYTES
    };
    let bytes = read_bounded_regular_file_sync(path, limit, &filename, image_mime.is_some())?;

    if let Some(expected_mime) = image_mime {
        if !has_valid_image_magic_bytes(expected_mime, &bytes) {
            return Err(format!(
                "Image '{filename}' does not match a valid {expected_mime} file signature."
            ));
        }
        let img = ImageAttachment::from_bytes(filename, &bytes).map_err(|e| e.to_string())?;
        return Ok(PendingAttachment::Image(img));
    }

    if is_pdf {
        if !has_pdf_magic_header(&bytes) {
            return Err(format!(
                "PDF '{filename}' does not have a valid %PDF- file header."
            ));
        }
        let extracted = extract_pdf_text(&bytes).map_err(|e| format!("PDF '{filename}': {e}"))?;
        let txt = TextAttachment::from_utf8(filename, extracted).map_err(|e| e.to_string())?;
        return Ok(PendingAttachment::Text(txt));
    }

    let content = String::from_utf8(bytes).map_err(|_| {
        format!(
            "Unsupported binary file '{}' (attach UTF-8 code/text, .pdf documents, or .png/.jpg/.webp images).",
            filename
        )
    })?;
    let txt = TextAttachment::from_utf8(filename, content).map_err(|e| e.to_string())?;
    Ok(PendingAttachment::Text(txt))
}

fn read_bounded_regular_file_sync(
    path: &Path,
    limit: u64,
    filename: &str,
    is_image: bool,
) -> Result<Vec<u8>, String> {
    let link_meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("Failed inspecting {}: {e}", path.display()))?;
    if link_meta.file_type().is_symlink() || !link_meta.is_file() {
        return Err(format!(
            "Attachment path must be a regular non-symlink file: {}",
            path.display()
        ));
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = opts
        .open(path)
        .map_err(|e| format!("Failed reading {}: {e}", path.display()))?;
    let meta = file
        .metadata()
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
        .map_err(|e| format!("Failed reading {filename}: {e}"))?;
    if (bytes.len() as u64) > limit {
        return Err(if is_image {
            format!("Image {filename} exceeds 20 MiB Vision attachment limit.")
        } else {
            format!("Document {filename} exceeds 32 MiB attachment limit.")
        });
    }
    Ok(bytes)
}
