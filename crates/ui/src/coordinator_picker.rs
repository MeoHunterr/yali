use std::path::Path;

use rfd::AsyncFileDialog;
use tokio::sync::mpsc;

use crate::coordinator::CoordinatorWorker;
use crate::message::{CoordinatorEvent, FilePickerTarget};

const CODE_AND_TEXT_EXTS: &[&str] = &[
    "pdf", "rs", "py", "ts", "tsx", "js", "jsx", "c", "cc", "cpp", "h", "hpp", "go", "java", "kt",
    "swift", "rb", "php", "sh", "bash", "zsh", "sql", "toml", "yaml", "yml", "json", "xml", "html",
    "css", "scss", "md", "txt", "csv", "log", "wgsl", "glsl",
];

const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp"];

impl CoordinatorWorker {
    pub(crate) fn dispatch_file_picker(
        &self,
        target: FilePickerTarget,
        initial_dir: Option<String>,
    ) {
        let tx = self.hub_events_tx.clone();
        let fallback_dir = self.settings.default_models_dir.clone();
        tokio::spawn(async move {
            let start_dir = initial_dir.or_else(|| {
                matches!(
                    target,
                    FilePickerTarget::GgufModel
                        | FilePickerTarget::GgufMmproj
                        | FilePickerTarget::ModelMmproj { .. }
                        | FilePickerTarget::ModelsDirectory
                        | FilePickerTarget::ScanModelsFolder
                )
                .then_some(fallback_dir)
            });
            run_native_picker(target, start_dir.as_deref(), tx).await;
        });
    }
}

async fn run_native_picker(
    target: FilePickerTarget,
    initial_dir: Option<&str>,
    tx: mpsc::Sender<CoordinatorEvent>,
) {
    let mut dialog = AsyncFileDialog::new();
    if let Some(dir) = initial_dir.map(str::trim).filter(|d| !d.is_empty()) {
        let p = Path::new(dir);
        if tokio::fs::metadata(p).await.is_ok_and(|m| m.is_dir()) {
            dialog = dialog.set_directory(p);
        }
    }

    let picked = match &target {
        FilePickerTarget::GgufModel => dialog
            .set_title("Select Local GGUF Model")
            .add_filter("GGUF Model", &["gguf"])
            .pick_file()
            .await
            .map(|h| h.path().to_path_buf()),
        FilePickerTarget::GgufMmproj | FilePickerTarget::ModelMmproj { .. } => dialog
            .set_title("Select Companion mmproj GGUF")
            .add_filter("GGUF Multimodal Projector", &["gguf"])
            .pick_file()
            .await
            .map(|h| h.path().to_path_buf()),
        FilePickerTarget::ModelsDirectory => dialog
            .set_title("Select Default Models Directory")
            .pick_folder()
            .await
            .map(|h| h.path().to_path_buf()),
        FilePickerTarget::ScanModelsFolder => dialog
            .set_title("Scan Folder for GGUF Models")
            .pick_folder()
            .await
            .map(|h| h.path().to_path_buf()),
        FilePickerTarget::LlamaBinary => pick_llama_binary(dialog).await,
        FilePickerTarget::ChatAttachment { allow_images } => {
            pick_chat_attachment(dialog, *allow_images).await
        }
    };

    if let Some(path) = picked {
        let _ = tx
            .send(CoordinatorEvent::PathPicked {
                target,
                path: path.to_string_lossy().into_owned(),
            })
            .await;
    }
}

async fn pick_llama_binary(dialog: AsyncFileDialog) -> Option<std::path::PathBuf> {
    let dialog = dialog.set_title("Select llama-server Binary");
    #[cfg(target_os = "windows")]
    let dialog = dialog.add_filter("Executable", &["exe"]);
    dialog.pick_file().await.map(|h| h.path().to_path_buf())
}

async fn pick_chat_attachment(
    dialog: AsyncFileDialog,
    allow_images: bool,
) -> Option<std::path::PathBuf> {
    let dialog = if allow_images {
        let mut combined = Vec::with_capacity(CODE_AND_TEXT_EXTS.len() + IMAGE_EXTS.len());
        combined.extend_from_slice(CODE_AND_TEXT_EXTS);
        combined.extend_from_slice(IMAGE_EXTS);
        dialog
            .set_title("Attach Document, Code, or Image")
            .add_filter("Documents, Code & Images", &combined)
            .add_filter("PDF Documents", &["pdf"])
            .add_filter("Images (PNG, JPG, WebP)", IMAGE_EXTS)
            .add_filter("Documents, Code & Text", CODE_AND_TEXT_EXTS)
    } else {
        dialog
            .set_title("Attach Document, Code, or Text File")
            .add_filter("Documents, Code & Text", CODE_AND_TEXT_EXTS)
            .add_filter("PDF Documents", &["pdf"])
    };
    dialog.pick_file().await.map(|h| h.path().to_path_buf())
}
