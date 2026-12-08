use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use tokio::io::AsyncReadExt;
use yali_core::{BackendKind, ImageAttachment, has_valid_image_magic_bytes};
use yali_hardware::inspect_mmproj_file;

use crate::coordinator::CoordinatorWorker;
use crate::coordinator_mmproj::mmproj_matches_model_stem;
use crate::message::{CoordinatorEvent, UiMessage};

pub(crate) const MAX_CLIPBOARD_IMAGE_BYTES: usize = 20 * 1024 * 1024;
const CLIPBOARD_CMD_TIMEOUT: Duration = Duration::from_secs(3);

const CLIPBOARD_IMAGE_MIMES: [(&str, &str); 3] = [
    ("image/png", "clipboard-image.png"),
    ("image/jpeg", "clipboard-image.jpg"),
    ("image/webp", "clipboard-image.webp"),
];

pub fn detect_clipboard_image_spec(
    bytes: &[u8],
) -> Result<Option<(&'static str, &'static str)>, String> {
    if bytes.is_empty() {
        return Ok(None);
    }
    if bytes.len() > MAX_CLIPBOARD_IMAGE_BYTES {
        return Err("Clipboard image exceeds 20 MiB Vision attachment limit.".to_owned());
    }
    for (mime, filename) in CLIPBOARD_IMAGE_MIMES {
        if has_valid_image_magic_bytes(mime, bytes) {
            return Ok(Some((mime, filename)));
        }
    }
    Ok(None)
}

pub(crate) async fn read_clipboard_image(
    max_image_dimension: Option<u32>,
) -> Result<Option<ImageAttachment>, String> {
    let Some(bytes) = fetch_platform_clipboard_image_bytes().await? else {
        return Ok(None);
    };
    let Some((mime, filename)) = detect_clipboard_image_spec(&bytes)? else {
        return Ok(None);
    };
    if let Some(max_px) = max_image_dimension
        && let Some((w, h)) = crate::coordinator_studio::parse_image_dimensions(mime, &bytes)
        && (w > max_px || h > max_px)
    {
        return Err(format!(
            "Clipboard image ({w}x{h}) exceeds max image dimension limit ({max_px} px — adjust in Settings -> Model Defaults)."
        ));
    }
    let name = filename.to_owned();
    let img = tokio::task::spawn_blocking(move || ImageAttachment::from_bytes(name, &bytes))
        .await
        .map_err(|e| format!("Clipboard image encoding task failed: {e}"))?
        .map_err(|e| e.to_string())?;
    Ok(Some(img))
}

#[cfg(target_os = "linux")]
async fn fetch_platform_clipboard_image_bytes() -> Result<Option<Vec<u8>>, String> {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    if wayland {
        for (mime, _) in CLIPBOARD_IMAGE_MIMES {
            if let Some(bytes) =
                run_bounded_clipboard_cmd("wl-paste", &["--no-newline", "--type", mime]).await?
            {
                return Ok(Some(bytes));
            }
        }
    }
    let x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
    if x11 {
        for (mime, _) in CLIPBOARD_IMAGE_MIMES {
            if let Some(bytes) =
                run_bounded_clipboard_cmd("xclip", &["-selection", "clipboard", "-t", mime, "-o"])
                    .await?
            {
                return Ok(Some(bytes));
            }
        }
    }
    Ok(None)
}

#[cfg(target_os = "windows")]
async fn fetch_platform_clipboard_image_bytes() -> Result<Option<Vec<u8>>, String> {
    const PS_SCRIPT: &str = concat!(
        "Add-Type -AssemblyName System.Windows.Forms; ",
        "$img = [System.Windows.Forms.Clipboard]::GetImage(); ",
        "if ($null -ne $img) { ",
        "$ms = New-Object System.IO.MemoryStream; ",
        "$img.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png); ",
        "$b = $ms.ToArray(); ",
        "[Console]::OpenStandardOutput().Write($b, 0, $b.Length) ",
        "}"
    );
    run_bounded_clipboard_cmd(
        "powershell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-Command",
            PS_SCRIPT,
        ],
    )
    .await
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
async fn fetch_platform_clipboard_image_bytes() -> Result<Option<Vec<u8>>, String> {
    run_bounded_clipboard_cmd("pngpaste", &["-"]).await
}

async fn run_bounded_clipboard_cmd(
    program: &str,
    args: &[&str],
) -> Result<Option<Vec<u8>>, String> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let Ok(mut child) = cmd.spawn() else {
        return Ok(None);
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill().await;
        return Ok(None);
    };
    let limit = u64::try_from(MAX_CLIPBOARD_IMAGE_BYTES).unwrap_or(u64::MAX);
    let read_fut = async move {
        let mut buf = Vec::new();
        stdout
            .take(limit.saturating_add(1))
            .read_to_end(&mut buf)
            .await
            .map_err(|e| format!("Failed reading clipboard output: {e}"))?;
        if buf.len() > MAX_CLIPBOARD_IMAGE_BYTES {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err("Clipboard image exceeds 20 MiB Vision attachment limit.".to_owned());
        }
        let status = child
            .wait()
            .await
            .map_err(|e| format!("Failed waiting for clipboard helper: {e}"))?;
        if !status.success() || buf.is_empty() {
            return Ok(None);
        }
        Ok(Some(buf))
    };
    match tokio::time::timeout(CLIPBOARD_CMD_TIMEOUT, read_fut).await {
        Ok(res) => res,
        Err(_) => Ok(None),
    }
}

impl CoordinatorWorker {
    pub(crate) async fn paste_clipboard_image(
        &self,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let max_dim = self.settings.max_image_dimension.max_px();
        if let Some(image) = read_clipboard_image(max_dim).await? {
            let _ = output
                .send(UiMessage::Coordinator(
                    CoordinatorEvent::ClipboardImageLoaded(image),
                ))
                .await;
        }
        Ok(())
    }

    pub(crate) async fn handle_dropped_gguf(
        &mut self,
        path: String,
        active_model_id: Option<String>,
        context_length: u32,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let meta = tokio::fs::symlink_metadata(&path)
            .await
            .map_err(|e| format!("Cannot read dropped GGUF '{}': {e}", path))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(format!("Dropped path is not a regular GGUF file: {path}"));
        }
        let path_owned = PathBuf::from(&path);
        let mmproj_check = tokio::task::spawn_blocking(move || inspect_mmproj_file(&path_owned))
            .await
            .map_err(|e| format!("GGUF inspection task failed: {e}"))?;
        if let Ok(mmproj_meta) = mmproj_check {
            return self
                .pair_or_reject_dropped_mmproj(
                    &path,
                    mmproj_meta.has_vision_encoder,
                    active_model_id,
                    output,
                )
                .await;
        }
        self.register_gguf(
            crate::coordinator_models::RegisterGgufRequest {
                path,
                mmproj_path: None,
                display_name: None,
                supports_reasoning: false,
                context_length,
            },
            output,
        )
        .await
    }

    async fn pair_or_reject_dropped_mmproj(
        &mut self,
        mmproj_path: &str,
        has_vision_encoder: bool,
        active_model_id: Option<String>,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        if !has_vision_encoder {
            return Err(
                "Dropped mmproj is audio-only and cannot be registered as a chat model or Vision projector."
                    .to_owned(),
            );
        }
        let models = self.repo.list_models().await.map_err(|e| e.to_string())?;
        let target = find_matching_model_for_mmproj(
            &models,
            Path::new(mmproj_path),
            active_model_id.as_deref(),
        );
        let Some(target) = target else {
            return Err(
                "Standalone mmproj cannot be registered as a primary chat model. Register the base GGUF first, then drop or attach this mmproj."
                    .to_owned(),
            );
        };
        self.update_model_capabilities(
            target.id,
            target.supports_reasoning,
            true,
            Some(mmproj_path.to_owned()),
            output,
        )
        .await
    }
}

fn find_matching_model_for_mmproj(
    models: &[yali_core::ModelDescriptor],
    mmproj_path: &Path,
    active_model_id: Option<&str>,
) -> Option<yali_core::ModelDescriptor> {
    let local: Vec<&yali_core::ModelDescriptor> = models
        .iter()
        .filter(|m| m.backend == BackendKind::LlamaServerLocal)
        .collect();
    if let Some(m) = local
        .iter()
        .find(|m| mmproj_matches_model_stem(Path::new(&m.location), mmproj_path))
    {
        return Some((*m).clone());
    }
    let mmproj_parent = mmproj_path.parent();
    if let Some(active_id) = active_model_id
        && let Some(m) = local
            .iter()
            .find(|m| m.id == active_id && Path::new(&m.location).parent() == mmproj_parent)
    {
        return Some((*m).clone());
    }
    let same_dir: Vec<&yali_core::ModelDescriptor> = local
        .into_iter()
        .filter(|m| Path::new(&m.location).parent() == mmproj_parent)
        .collect();
    (same_dir.len() == 1).then(|| same_dir[0].clone())
}
