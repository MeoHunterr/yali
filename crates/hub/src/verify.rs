use std::fs::OpenOptions;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};
use tokio::sync::watch;
use yali_core::{
    BackendKind, CoreError, DownloadJob, GgufMetadata, ModelDescriptor, QuantFile,
    StorageRepository, validate_relative_filename,
};
use yali_hardware::{inspect_mmproj_file, parse_gguf_file, verify_gguf_magic_file};

use crate::downloader::ControlSignal;
use crate::engine_archive_fs::apply_no_follow_std;
use crate::error::HubError;
use crate::quants::is_mmproj_filename;

pub fn resolve_final_path(target_dir: &Path, filename: &str) -> Result<PathBuf, CoreError> {
    validate_relative_filename(filename)?;
    let mut out = target_dir.to_path_buf();
    for segment in filename.split('/') {
        out.push(segment);
    }
    Ok(out)
}

pub fn resolve_part_path(final_path: &Path) -> PathBuf {
    let mut os = final_path.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

pub fn resolve_etag_path(part_path: &Path) -> PathBuf {
    let mut os = part_path.as_os_str().to_os_string();
    os.push(".etag");
    PathBuf::from(os)
}

pub(crate) async fn remove_part_files(job: &DownloadJob) {
    for file in &job.files {
        if let Ok(final_path) = resolve_final_path(&job.target_dir, &file.filename) {
            let part_path = resolve_part_path(&final_path);
            let _ = tokio::fs::remove_file(&part_path).await;
            let _ = tokio::fs::remove_file(resolve_etag_path(&part_path)).await;
        }
    }
}

pub(crate) fn verify_rename_and_register(
    job: &DownloadJob,
    storage: &Arc<dyn StorageRepository>,
    signal_rx: &watch::Receiver<Option<ControlSignal>>,
) -> Result<ModelDescriptor, CoreError> {
    let mut primary_gguf: Option<GgufMetadata> = None;
    let mut weight_bytes_total = 0_u64;

    for (idx, file) in job.files.iter().enumerate() {
        check_interrupted(signal_rx)?;
        reject_symlink_ancestors(&job.target_dir, &file.filename)?;
        let final_path = resolve_final_path(&job.target_dir, &file.filename)?;
        let part_path = resolve_part_path(&final_path);
        let has_part = has_part_entry(&part_path)?;
        let inspect_path = if has_part { &part_path } else { &final_path };

        if let Err(err) = verify_single_file(idx == 0, file, inspect_path, signal_rx) {
            if has_part && !matches!(err, CoreError::Cancelled) {
                let _ = std::fs::remove_file(&part_path);
                let _ = std::fs::remove_file(resolve_etag_path(&part_path));
            }
            return Err(err);
        }

        if idx == 0 {
            let parsed = parse_gguf_file(inspect_path).inspect_err(|_| {
                if has_part {
                    let _ = std::fs::remove_file(&part_path);
                    let _ = std::fs::remove_file(resolve_etag_path(&part_path));
                }
            })?;
            primary_gguf = Some(parsed);
        }
        if !is_mmproj_filename(&file.filename) {
            weight_bytes_total = weight_bytes_total.saturating_add(file.size_bytes);
        }
    }

    check_interrupted(signal_rx)?;
    rename_verified_parts(job)?;
    let gguf_meta = primary_gguf.ok_or_else(|| {
        CoreError::Validation("missing primary GGUF metadata after verification".to_owned())
    })?;
    let model = build_registered_descriptor(job, gguf_meta, weight_bytes_total)?;
    storage.upsert_model(&model)?;
    Ok(model)
}

fn build_registered_descriptor(
    job: &DownloadJob,
    mut gguf_meta: GgufMetadata,
    weight_bytes_total: u64,
) -> Result<ModelDescriptor, CoreError> {
    let primary_file = job
        .files
        .first()
        .ok_or_else(|| CoreError::Validation("download job has no files to register".to_owned()))?;
    let primary_final = resolve_final_path(&job.target_dir, &primary_file.filename)?;
    let mmproj_final = job
        .files
        .iter()
        .find(|f| is_mmproj_filename(&f.filename))
        .map(|f| resolve_final_path(&job.target_dir, &f.filename))
        .transpose()?;
    let supports_vision = mmproj_final
        .as_deref()
        .is_some_and(|path| inspect_mmproj_file(path).is_ok_and(|meta| meta.has_vision_encoder));
    let mmproj_path = mmproj_final.map(|p| p.to_string_lossy().into_owned());
    if weight_bytes_total > 0 {
        gguf_meta.file_size_bytes = weight_bytes_total;
    }
    let short_repo = job
        .repo_id
        .split_once('/')
        .map_or(job.repo_id.as_str(), |(_, name)| name);
    Ok(ModelDescriptor {
        id: format!("{}:{}", job.repo_id, job.quant_label),
        display_name: format!("{short_repo} ({})", job.quant_label),
        backend: BackendKind::LlamaServerLocal,
        location: primary_final.to_string_lossy().into_owned(),
        gguf: Some(gguf_meta),
        supports_vision,
        mmproj_path,
        supports_reasoning: job.supports_reasoning,
    })
}

pub(crate) async fn inspect_disk_bytes(job: &DownloadJob) -> u64 {
    let mut sum = 0_u64;
    for file in &job.files {
        let Ok(final_path) = resolve_final_path(&job.target_dir, &file.filename) else {
            continue;
        };
        if file_has_len(&final_path, file.size_bytes).await {
            sum = sum.saturating_add(file.size_bytes);
            continue;
        }
        let part_path = resolve_part_path(&final_path);
        if let Ok(meta) = tokio::fs::symlink_metadata(&part_path).await
            && !meta.file_type().is_symlink()
            && meta.len() <= file.size_bytes
        {
            sum = sum.saturating_add(meta.len());
        }
    }
    sum
}

pub(crate) async fn file_has_len(path: &Path, expected_len: u64) -> bool {
    tokio::fs::symlink_metadata(path)
        .await
        .is_ok_and(|m| !m.file_type().is_symlink() && m.len() == expected_len)
}

fn verify_single_file(
    is_primary: bool,
    file: &QuantFile,
    path: &Path,
    signal_rx: &watch::Receiver<Option<ControlSignal>>,
) -> Result<(), CoreError> {
    let meta = std::fs::symlink_metadata(path).map_err(HubError::Io)?;
    if meta.file_type().is_symlink() {
        return Err(CoreError::Validation(format!(
            "refusing to verify symlink at {}",
            path.display()
        )));
    }
    let actual_len = meta.len();
    if actual_len != file.size_bytes {
        return Err(HubError::SizeMismatch {
            filename: file.filename.clone(),
            expected: file.size_bytes,
            actual: actual_len,
        }
        .into());
    }

    if let Some(expected_hex) = &file.sha256 {
        let actual_hex = compute_sha256_hex(path, signal_rx)?;
        if !actual_hex.eq_ignore_ascii_case(expected_hex) {
            return Err(HubError::IntegrityMismatch {
                filename: file.filename.clone(),
                expected: expected_hex.to_ascii_lowercase(),
                actual: actual_hex,
            }
            .into());
        }
    } else {
        tracing::warn!(
            filename = %file.filename,
            "GGUF file has no upstream sha256 digest; verified size and GGUF magic only"
        );
    }

    if !is_primary {
        let _ = verify_gguf_magic_file(path)?;
    }
    Ok(())
}

fn compute_sha256_hex(
    path: &Path,
    signal_rx: &watch::Receiver<Option<ControlSignal>>,
) -> Result<String, CoreError> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    apply_no_follow_std(&mut opts);
    let mut reader = opts.open(path).map_err(HubError::Io)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; 64 * 1024];
    loop {
        check_interrupted(signal_rx)?;
        let n = reader.read(&mut buf).map_err(HubError::Io)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(hex)
}

fn has_part_entry(part_path: &Path) -> Result<bool, CoreError> {
    match std::fs::symlink_metadata(part_path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(CoreError::Validation(format!(
            "refusing to verify symlink part file {}",
            part_path.display()
        ))),
        Ok(_) => Ok(true),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(HubError::Io(err).into()),
    }
}

fn reject_symlink_ancestors(target_dir: &Path, filename: &str) -> Result<(), CoreError> {
    let mut cur = target_dir.to_path_buf();
    if let Ok(meta) = std::fs::symlink_metadata(&cur)
        && meta.file_type().is_symlink()
    {
        return Err(CoreError::Validation(format!(
            "refusing to verify inside symlink directory {}",
            cur.display()
        )));
    }
    let segments: Vec<&str> = filename.split('/').collect();
    for segment in segments.iter().take(segments.len().saturating_sub(1)) {
        cur.push(segment);
        if let Ok(meta) = std::fs::symlink_metadata(&cur)
            && meta.file_type().is_symlink()
        {
            return Err(CoreError::Validation(format!(
                "refusing to traverse symlink directory {}",
                cur.display()
            )));
        }
    }
    Ok(())
}

fn rename_verified_parts(job: &DownloadJob) -> Result<(), CoreError> {
    for file in &job.files {
        reject_symlink_ancestors(&job.target_dir, &file.filename)?;
        let final_path = resolve_final_path(&job.target_dir, &file.filename)?;
        if let Ok(meta) = std::fs::symlink_metadata(&final_path)
            && meta.file_type().is_symlink()
        {
            return Err(CoreError::Validation(format!(
                "refusing to overwrite symlink at {}",
                final_path.display()
            )));
        }
        let part_path = resolve_part_path(&final_path);
        if let Ok(meta) = std::fs::symlink_metadata(&part_path) {
            if meta.file_type().is_symlink() {
                return Err(CoreError::Validation(format!(
                    "refusing to rename symlink part file {}",
                    part_path.display()
                )));
            }
            #[cfg(windows)]
            if std::fs::symlink_metadata(&final_path).is_ok() {
                let _ = std::fs::remove_file(&final_path);
            }
            std::fs::rename(&part_path, &final_path).map_err(HubError::Io)?;
            let _ = std::fs::remove_file(resolve_etag_path(&part_path));
        }
    }
    Ok(())
}

fn check_interrupted(signal_rx: &watch::Receiver<Option<ControlSignal>>) -> Result<(), CoreError> {
    if signal_rx.borrow().is_some() {
        return Err(CoreError::Cancelled);
    }
    Ok(())
}
