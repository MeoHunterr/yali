use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::widget::text_editor;
use yali_core::{
    ImageAttachment, MAX_ATTACHMENTS_PER_TURN, PendingAttachment, infer_image_mime_type,
};

use crate::message::{ActiveView, CoordinatorCommand, LibraryTab};
use crate::state::AppState;

const DROPPABLE_CHAT_EXTS: &[&str] = &[
    "pdf", "png", "jpg", "jpeg", "webp", "txt", "md", "json", "toml", "yaml", "yml", "rs", "py",
    "c", "h", "cpp", "cc", "cxx", "hpp", "js", "jsx", "ts", "tsx", "go", "sh", "bash", "zsh",
    "log", "csv", "sql", "xml", "html", "css", "wgsl", "glsl",
];

pub(crate) fn is_supported_chat_drop_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    DROPPABLE_CHAT_EXTS
        .iter()
        .any(|allowed| ext.eq_ignore_ascii_case(allowed))
}

pub(crate) fn is_gguf_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"))
}

pub(crate) fn format_attachment_bytes(bytes: usize) -> String {
    const MIB: usize = 1024 * 1024;
    const KIB: usize = 1024;
    if bytes >= MIB {
        format!("{:.1} MB", bytes as f64 / MIB as f64)
    } else if bytes >= KIB {
        format!("{} KB", bytes.div_ceil(KIB))
    } else {
        format!("{bytes} B")
    }
}

impl AppState {
    pub(crate) fn handle_file_dropped(&mut self, path: PathBuf) {
        let path_str = path.to_string_lossy().into_owned();
        if is_gguf_path(&path) {
            let context_length = self
                .active_conversation()
                .map_or(4096, |c| c.params.context_length);
            self.hub.library_tab = LibraryTab::Installed;
            self.switch_view(ActiveView::Library);
            self.clear_toast();
            self.dispatch(CoordinatorCommand::HandleDroppedGguf {
                path: path_str,
                active_model_id: self.active_model_id.clone(),
                context_length,
            });
            return;
        }
        if is_supported_chat_drop_extension(&path) {
            if self.active_view != ActiveView::Chat {
                self.show_notice(
                    "Switch to Chat to attach files, or drop a .gguf model to register it.",
                );
                return;
            }
            if self.studio.pending_attachments.len() >= MAX_ATTACHMENTS_PER_TURN {
                self.show_error(format!(
                    "Maximum {MAX_ATTACHMENTS_PER_TURN} attachments per turn reached."
                ));
                return;
            }
            if infer_image_mime_type(&path_str).is_some() && !self.check_vision_attachment_allowed()
            {
                return;
            }
            self.clear_toast();
            self.dispatch(CoordinatorCommand::LoadAttachment { path: path_str });
            return;
        }
        self.show_error(
            "Unsupported file type dropped. Drop a .gguf model or supported chat/image file.",
        );
    }

    pub(crate) fn handle_clipboard_text_read(&mut self, maybe_text: Option<String>) {
        if self.active_view != ActiveView::Chat {
            return;
        }
        if let Some(text) = maybe_text
            && !text.is_empty()
        {
            self.composer_content
                .perform(text_editor::Action::Edit(text_editor::Edit::Paste(
                    Arc::new(text),
                )));
            self.refresh_composer_metrics();
            return;
        }
        if self.studio.pending_attachments.len() >= MAX_ATTACHMENTS_PER_TURN {
            self.show_error(format!(
                "Maximum {MAX_ATTACHMENTS_PER_TURN} attachments per turn reached."
            ));
            return;
        }
        self.dispatch(CoordinatorCommand::PasteClipboardImage);
    }

    pub(crate) fn handle_clipboard_image_loaded(&mut self, img: ImageAttachment) {
        if self.active_view != ActiveView::Chat {
            return;
        }
        if !self.check_vision_attachment_allowed() {
            return;
        }
        if self.studio.pending_attachments.len() >= MAX_ATTACHMENTS_PER_TURN {
            self.show_error(format!(
                "Maximum {MAX_ATTACHMENTS_PER_TURN} attachments per turn reached."
            ));
            return;
        }
        let size_label = format_attachment_bytes(img.estimated_decoded_bytes());
        self.studio
            .pending_attachments
            .push(PendingAttachment::Image(img));
        self.show_notice(format!("Attached clipboard image ({size_label})"));
    }
}
