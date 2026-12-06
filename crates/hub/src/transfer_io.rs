use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reqwest::StatusCode;
use tokio::fs::{File, OpenOptions};
use tokio::sync::watch;
use yali_core::{CoreError, QuantFile};

use crate::downloader::ControlSignal;
use crate::engine_archive_fs::apply_no_follow_tokio;
use crate::error::HubError;
use crate::verify::{file_has_len, resolve_final_path, resolve_part_path};

pub(crate) struct ProgressTracker {
    interval: Duration,
    last_emit: Instant,
    last_bytes: u64,
    smoothed_bps: f64,
}

impl ProgressTracker {
    pub(crate) fn new(interval: Duration, initial_bytes: u64) -> Self {
        Self {
            interval,
            last_emit: Instant::now(),
            last_bytes: initial_bytes,
            smoothed_bps: 0.0,
        }
    }

    pub(crate) fn reset_baseline(&mut self, baseline_bytes: u64) {
        self.last_bytes = baseline_bytes;
        self.last_emit = Instant::now();
    }

    pub(crate) fn maybe_sample(
        &mut self,
        current_bytes: u64,
        total_bytes: u64,
    ) -> Option<(u64, Option<u64>)> {
        let elapsed = self.last_emit.elapsed();
        if elapsed < self.interval {
            return None;
        }
        let delta = current_bytes.saturating_sub(self.last_bytes);
        let secs = elapsed.as_secs_f64().max(1e-6);
        let instant_bps = (delta as f64) / secs;
        // Exponential moving average (alpha = 0.3) dampens TCP burstiness for stable ETA display.
        self.smoothed_bps = if self.smoothed_bps <= 0.0 {
            instant_bps
        } else {
            (0.3 * instant_bps) + (0.7 * self.smoothed_bps)
        };
        self.last_emit = Instant::now();
        self.last_bytes = current_bytes;

        let speed_bps = self.smoothed_bps.round().max(0.0) as u64;
        let remaining = total_bytes.saturating_sub(current_bytes);
        let eta_secs = (speed_bps > 0).then(|| remaining.div_ceil(speed_bps));
        Some((speed_bps, eta_secs))
    }
}

pub(crate) async fn ensure_not_symlink_async(path: &Path) -> Result<(), CoreError> {
    match tokio::fs::symlink_metadata(path).await {
        Ok(meta) if meta.file_type().is_symlink() => Err(CoreError::Validation(format!(
            "refusing to follow symlink at {}",
            path.display()
        ))),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(HubError::Io(err).into()),
    }
}

async fn ensure_safe_parent_dirs_async(target_dir: &Path, filename: &str) -> Result<(), CoreError> {
    let mut cur = target_dir.to_path_buf();
    ensure_not_symlink_async(&cur).await?;
    let segments: Vec<&str> = filename.split('/').collect();
    for segment in segments.iter().take(segments.len().saturating_sub(1)) {
        cur.push(segment);
        match tokio::fs::symlink_metadata(&cur).await {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(CoreError::Validation(format!(
                    "refusing to traverse symlink directory {}",
                    cur.display()
                )));
            }
            Ok(meta) if !meta.is_dir() => {
                return Err(CoreError::Validation(format!(
                    "download parent is not a directory: {}",
                    cur.display()
                )));
            }
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => {
                tokio::fs::create_dir(&cur).await.map_err(HubError::Io)?;
            }
            Err(err) => return Err(HubError::Io(err).into()),
        }
    }
    Ok(())
}

pub(crate) async fn prepare_part_offset(
    target_dir: &Path,
    file: &QuantFile,
    prior_bytes: u64,
    tracker: &mut ProgressTracker,
) -> Result<Option<(PathBuf, u64)>, CoreError> {
    let final_path = resolve_final_path(target_dir, &file.filename)?;
    tokio::fs::create_dir_all(target_dir)
        .await
        .map_err(HubError::Io)?;
    ensure_safe_parent_dirs_async(target_dir, &file.filename).await?;
    ensure_not_symlink_async(&final_path).await?;
    if file_has_len(&final_path, file.size_bytes).await {
        return Ok(None);
    }
    let part_path = resolve_part_path(&final_path);
    ensure_not_symlink_async(&part_path).await?;
    let mut offset = tokio::fs::symlink_metadata(&part_path)
        .await
        .map_or(0, |m| m.len());
    if offset > file.size_bytes {
        let _ = tokio::fs::remove_file(&part_path).await;
        offset = 0;
        tracker.reset_baseline(prior_bytes);
    }
    if offset == file.size_bytes {
        return Ok(None);
    }
    Ok(Some((part_path, offset)))
}

pub(crate) async fn open_part_for_response(
    url: &str,
    status: StatusCode,
    part_path: &Path,
    offset: u64,
    prior_bytes: u64,
    tracker: &mut ProgressTracker,
) -> Result<(File, u64), CoreError> {
    ensure_not_symlink_async(part_path).await?;
    if status == StatusCode::PARTIAL_CONTENT && offset > 0 {
        let mut opts = OpenOptions::new();
        opts.create(true).append(true);
        apply_no_follow_tokio(&mut opts);
        let file = opts.open(part_path).await.map_err(HubError::Io)?;
        return Ok((file, offset));
    }
    if status == StatusCode::OK {
        if offset > 0 {
            tracker.reset_baseline(prior_bytes);
        }
        let mut opts = OpenOptions::new();
        opts.create(true).write(true).truncate(true);
        apply_no_follow_tokio(&mut opts);
        let file = opts.open(part_path).await.map_err(HubError::Io)?;
        return Ok((file, 0));
    }
    Err(HubError::HttpStatus {
        status: status.as_u16(),
        endpoint: url.to_owned(),
        message: format!("HTTP status {status}"),
    }
    .into())
}

pub(crate) async fn wait_signal(
    signal_rx: &mut watch::Receiver<Option<ControlSignal>>,
) -> ControlSignal {
    loop {
        if let Some(sig) = *signal_rx.borrow_and_update() {
            return sig;
        }
        if signal_rx.changed().await.is_err() {
            return ControlSignal::Cancel;
        }
    }
}
