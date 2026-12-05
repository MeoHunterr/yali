use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use reqwest::StatusCode;
use reqwest::header::RANGE;
use tokio::fs::{File, OpenOptions};
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;
use yali_core::{CoreError, DownloadJob, DownloadState, QuantFile};

use crate::downloader::{ControlSignal, DownloadEvent, DownloadManager, now_unix_ms};
use crate::error::HubError;
use crate::verify::{
    file_has_len, inspect_disk_bytes, remove_part_files, resolve_final_path, resolve_part_path,
    verify_rename_and_register,
};

enum FileTransferStatus {
    Completed,
    Interrupted(ControlSignal),
}

struct ProgressTracker {
    interval: Duration,
    last_emit: Instant,
    last_bytes: u64,
    smoothed_bps: f64,
}

impl ProgressTracker {
    fn new(interval: Duration, initial_bytes: u64) -> Self {
        Self {
            interval,
            last_emit: Instant::now(),
            last_bytes: initial_bytes,
            smoothed_bps: 0.0,
        }
    }

    fn reset_baseline(&mut self, baseline_bytes: u64) {
        self.last_bytes = baseline_bytes;
        self.last_emit = Instant::now();
    }

    fn maybe_sample(&mut self, current_bytes: u64, total_bytes: u64) -> Option<(u64, Option<u64>)> {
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

impl DownloadManager {
    pub(crate) async fn run_job(
        &self,
        mut job: DownloadJob,
        mut signal_rx: watch::Receiver<Option<ControlSignal>>,
    ) {
        let pre_sig = *signal_rx.borrow();
        if let Some(sig) = pre_sig {
            self.apply_interruption(&mut job, sig).await;
            return;
        }

        let initial_bytes = inspect_disk_bytes(&job).await;
        job.downloaded_bytes = initial_bytes.min(job.total_bytes);
        job.state = DownloadState::Downloading;
        job.speed_bps = 0;
        job.eta_secs = None;
        job.error = None;
        job.updated_at_unix_ms = now_unix_ms().max(job.created_at_unix_ms);
        let _ = self.save_and_emit(&job).await;

        let mut tracker = ProgressTracker::new(self.progress_interval, job.downloaded_bytes);
        let mut completed_prior = 0_u64;
        let files = job.files.clone();

        for file in &files {
            match self
                .transfer_file(
                    &mut job,
                    file,
                    completed_prior,
                    &mut tracker,
                    &mut signal_rx,
                )
                .await
            {
                Ok(FileTransferStatus::Completed) => {
                    completed_prior = completed_prior.saturating_add(file.size_bytes);
                    job.downloaded_bytes = completed_prior.min(job.total_bytes);
                }
                Ok(FileTransferStatus::Interrupted(sig)) => {
                    self.apply_interruption(&mut job, sig).await;
                    return;
                }
                Err(err) => {
                    self.fail_job(&mut job, err).await;
                    return;
                }
            }
        }

        self.finish_verification(&mut job, signal_rx).await;
    }

    async fn transfer_file(
        &self,
        job: &mut DownloadJob,
        file: &QuantFile,
        prior_bytes: u64,
        tracker: &mut ProgressTracker,
        signal_rx: &mut watch::Receiver<Option<ControlSignal>>,
    ) -> Result<FileTransferStatus, CoreError> {
        let Some((part_path, offset)) =
            prepare_part_offset(&job.target_dir, file, prior_bytes, tracker).await?
        else {
            return Ok(FileTransferStatus::Completed);
        };
        let url = self
            .client
            .resolve_download_url(&job.repo_id, &file.filename)?;
        let mut req = self.client.apply_auth(self.client.http_client().get(&url));
        if offset > 0 {
            req = req.header(RANGE, format!("bytes={offset}-"));
        }
        let resp = tokio::select! {
            sig = wait_signal(signal_rx) => return Ok(FileTransferStatus::Interrupted(sig)),
            res = req.send() => res.map_err(HubError::from)?,
        };
        if !matches!(resp.status(), StatusCode::OK | StatusCode::PARTIAL_CONTENT) {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            return Err(HubError::HttpStatus {
                status,
                endpoint: url,
                message: body,
            }
            .into());
        }
        let (mut out_file, mut written) = open_part_for_response(
            &url,
            resp.status(),
            &part_path,
            offset,
            prior_bytes,
            tracker,
        )
        .await?;
        self.pump_response_stream(
            job,
            file,
            &part_path,
            resp,
            &mut out_file,
            &mut written,
            prior_bytes,
            tracker,
            signal_rx,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn pump_response_stream(
        &self,
        job: &mut DownloadJob,
        file: &QuantFile,
        part_path: &Path,
        resp: reqwest::Response,
        out_file: &mut File,
        written: &mut u64,
        prior_bytes: u64,
        tracker: &mut ProgressTracker,
        signal_rx: &mut watch::Receiver<Option<ControlSignal>>,
    ) -> Result<FileTransferStatus, CoreError> {
        let mut stream = resp.bytes_stream();
        loop {
            tokio::select! {
                biased;
                sig = wait_signal(signal_rx) => {
                    let _ = out_file.flush().await;
                    job.downloaded_bytes = prior_bytes.saturating_add(*written).min(job.total_bytes);
                    return Ok(FileTransferStatus::Interrupted(sig));
                }
                chunk = stream.next() => match chunk {
                    None => {
                        out_file.flush().await.map_err(HubError::Io)?;
                        return Ok(FileTransferStatus::Completed);
                    }
                    Some(Err(err)) => {
                        let _ = out_file.flush().await;
                        return Err(HubError::Http(err).into());
                    }
                    Some(Ok(bytes)) => {
                        let next_written = written.saturating_add(u64::try_from(bytes.len()).unwrap_or(0));
                        if next_written > file.size_bytes {
                            let _ = out_file.flush().await;
                            let _ = tokio::fs::remove_file(part_path).await;
                            return Err(HubError::SizeMismatch {
                                filename: file.filename.clone(),
                                expected: file.size_bytes,
                                actual: next_written,
                            }.into());
                        }
                        out_file.write_all(&bytes).await.map_err(HubError::Io)?;
                        *written = next_written;
                        let current = prior_bytes.saturating_add(*written).min(job.total_bytes);
                        job.downloaded_bytes = current;
                        if let Some((speed_bps, eta_secs)) = tracker.maybe_sample(current, job.total_bytes) {
                            job.speed_bps = speed_bps;
                            job.eta_secs = eta_secs;
                            job.updated_at_unix_ms = now_unix_ms().max(job.created_at_unix_ms);
                            let _ = self.save_and_emit(job).await;
                        }
                    }
                }
            }
        }
    }

    async fn finish_verification(
        &self,
        job: &mut DownloadJob,
        signal_rx: watch::Receiver<Option<ControlSignal>>,
    ) {
        job.state = DownloadState::Verifying;
        job.downloaded_bytes = job.total_bytes;
        job.speed_bps = 0;
        job.eta_secs = Some(0);
        job.updated_at_unix_ms = now_unix_ms().max(job.created_at_unix_ms);
        let _ = self.save_and_emit(job).await;

        let job_snapshot = job.clone();
        let storage = Arc::clone(&self.storage);
        let sig_for_verify = signal_rx.clone();
        let verify_res = tokio::task::spawn_blocking(move || {
            verify_rename_and_register(&job_snapshot, &storage, &sig_for_verify)
        })
        .await;

        match verify_res {
            Ok(Ok(model)) => {
                let _ = self.events_tx.send(DownloadEvent::ModelRegistered {
                    download_id: job.id.clone(),
                    model,
                });
                job.state = DownloadState::Completed;
                job.downloaded_bytes = job.total_bytes;
                job.speed_bps = 0;
                job.eta_secs = Some(0);
                job.error = None;
                job.updated_at_unix_ms = now_unix_ms().max(job.created_at_unix_ms);
                let _ = self.save_and_emit(job).await;
            }
            Ok(Err(CoreError::Cancelled)) => {
                let sig = { signal_rx.borrow().unwrap_or(ControlSignal::Cancel) };
                self.apply_interruption(job, sig).await;
            }
            Ok(Err(err)) => self.fail_job(job, err).await,
            Err(join_err) => {
                self.fail_job(job, HubError::TaskJoin(join_err.to_string()).into())
                    .await;
            }
        }
    }

    async fn apply_interruption(&self, job: &mut DownloadJob, sig: ControlSignal) {
        match sig {
            ControlSignal::Pause => {
                job.state = DownloadState::Paused;
                job.speed_bps = 0;
                job.eta_secs = None;
            }
            ControlSignal::Cancel => {
                remove_part_files(job).await;
                job.state = DownloadState::Cancelled;
                job.downloaded_bytes = 0;
                job.speed_bps = 0;
                job.eta_secs = None;
            }
        }
        job.updated_at_unix_ms = now_unix_ms().max(job.created_at_unix_ms);
        let _ = self.save_and_emit(job).await;
    }

    async fn fail_job(&self, job: &mut DownloadJob, err: CoreError) {
        job.state = DownloadState::Failed;
        job.speed_bps = 0;
        job.eta_secs = None;
        job.error = Some(err.to_string());
        job.updated_at_unix_ms = now_unix_ms().max(job.created_at_unix_ms);
        let _ = self.save_and_emit(job).await;
    }
}

async fn prepare_part_offset(
    target_dir: &Path,
    file: &QuantFile,
    prior_bytes: u64,
    tracker: &mut ProgressTracker,
) -> Result<Option<(std::path::PathBuf, u64)>, CoreError> {
    let final_path = resolve_final_path(target_dir, &file.filename)?;
    if let Some(parent) = final_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(HubError::Io)?;
    }
    if file_has_len(&final_path, file.size_bytes).await {
        return Ok(None);
    }
    let part_path = resolve_part_path(&final_path);
    let mut offset = tokio::fs::metadata(&part_path).await.map_or(0, |m| m.len());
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

async fn open_part_for_response(
    url: &str,
    status: StatusCode,
    part_path: &Path,
    offset: u64,
    prior_bytes: u64,
    tracker: &mut ProgressTracker,
) -> Result<(File, u64), CoreError> {
    if status == StatusCode::PARTIAL_CONTENT && offset > 0 {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(part_path)
            .await
            .map_err(HubError::Io)?;
        return Ok((file, offset));
    }
    if status == StatusCode::OK {
        if offset > 0 {
            tracker.reset_baseline(prior_bytes);
        }
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(part_path)
            .await
            .map_err(HubError::Io)?;
        return Ok((file, 0));
    }
    Err(HubError::HttpStatus {
        status: status.as_u16(),
        endpoint: url.to_owned(),
        message: format!("HTTP status {status}"),
    }
    .into())
}

async fn wait_signal(signal_rx: &mut watch::Receiver<Option<ControlSignal>>) -> ControlSignal {
    loop {
        if let Some(sig) = *signal_rx.borrow_and_update() {
            return sig;
        }
        if signal_rx.changed().await.is_err() {
            return ControlSignal::Cancel;
        }
    }
}
