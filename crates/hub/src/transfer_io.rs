use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reqwest::StatusCode;
use reqwest::header::{CONTENT_RANGE, ETAG, HeaderMap};
use tokio::fs::{File, OpenOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;
use yali_core::{CoreError, QuantFile};

use crate::downloader::ControlSignal;
use crate::engine_archive_fs::apply_no_follow_tokio;
use crate::error::HubError;
use crate::verify::{file_has_len, resolve_etag_path, resolve_final_path, resolve_part_path};

const MAX_ETAG_BYTES: usize = 256;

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
        remove_part_and_etag(&part_path).await;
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

pub(crate) async fn remove_part_and_etag(part_path: &Path) {
    let _ = tokio::fs::remove_file(part_path).await;
    let _ = tokio::fs::remove_file(resolve_etag_path(part_path)).await;
}

pub(crate) fn extract_strong_etag(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(ETAG)?.to_str().ok()?.trim();
    if !is_valid_strong_etag(raw) {
        return None;
    }
    Some(raw.to_owned())
}

fn is_valid_strong_etag(raw: &str) -> bool {
    if raw.is_empty() || raw.len() > MAX_ETAG_BYTES {
        return false;
    }
    // RFC 9110 §13.1.5 forbids weak validators ("W/...") in If-Range headers.
    if raw.starts_with("W/") || raw.starts_with("w/") {
        return false;
    }
    raw.starts_with('"')
        && raw.ends_with('"')
        && raw.len() >= 2
        && !raw.chars().any(char::is_control)
}

pub(crate) async fn read_part_etag(part_path: &Path) -> Option<String> {
    let etag_path = resolve_etag_path(part_path);
    if ensure_not_symlink_async(&etag_path).await.is_err() {
        return None;
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    apply_no_follow_tokio(&mut opts);
    let file = opts.open(&etag_path).await.ok()?;
    let mut buf = Vec::new();
    file.take(u64::try_from(MAX_ETAG_BYTES + 1).unwrap_or(257))
        .read_to_end(&mut buf)
        .await
        .ok()?;
    let text = std::str::from_utf8(&buf).ok()?.trim();
    is_valid_strong_etag(text).then(|| text.to_owned())
}

pub(crate) async fn write_part_etag(part_path: &Path, etag: Option<&str>) {
    let etag_path = resolve_etag_path(part_path);
    if ensure_not_symlink_async(&etag_path).await.is_err() {
        return;
    }
    let Some(clean) = etag.filter(|e| is_valid_strong_etag(e)) else {
        let _ = tokio::fs::remove_file(&etag_path).await;
        return;
    };
    let mut opts = OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    apply_no_follow_tokio(&mut opts);
    if let Ok(mut file) = opts.open(&etag_path).await {
        let _ = file.write_all(clean.as_bytes()).await;
        let _ = file.flush().await;
    }
}

pub(crate) fn parse_content_range_total(headers: &HeaderMap) -> Option<u64> {
    let raw = headers.get(CONTENT_RANGE)?.to_str().ok()?.trim();
    let rest = raw.strip_prefix("bytes ")?;
    let (_, total_str) = rest.split_once('/')?;
    total_str.trim().parse::<u64>().ok()
}

pub(crate) fn content_range_matches_offset(headers: &HeaderMap, expected_offset: u64) -> bool {
    let Some(raw) = headers.get(CONTENT_RANGE).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let Some(rest) = raw.trim().strip_prefix("bytes ") else {
        return false;
    };
    let Some((range_part, _)) = rest.split_once('/') else {
        return false;
    };
    let Some((start_str, _)) = range_part.split_once('-') else {
        return false;
    };
    start_str.trim().parse::<u64>().ok() == Some(expected_offset)
}
