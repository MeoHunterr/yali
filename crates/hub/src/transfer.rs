use std::sync::Arc;

use futures::StreamExt;
use reqwest::StatusCode;
use reqwest::header::{IF_RANGE, RANGE};
use tokio::fs::File;
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;
use yali_core::{CoreError, DownloadJob, DownloadState, QuantFile};

use crate::downloader::{ControlSignal, DownloadEvent, DownloadManager, now_unix_ms};
use crate::error::HubError;
use crate::http::{
    ERROR_SNIPPET_CHARS, MAX_ERROR_RESPONSE_BYTES, read_truncated_error_bytes, truncate_snippet,
};
use crate::transfer_io::{
    ProgressTracker, content_range_matches_offset, extract_strong_etag, open_part_for_response,
    parse_content_range_total, prepare_part_offset, read_part_etag, remove_part_and_etag,
    wait_signal, write_part_etag,
};
use crate::verify::{inspect_disk_bytes, remove_part_files, verify_rename_and_register};

enum FileTransferStatus {
    Completed,
    Interrupted(ControlSignal),
}

enum RangeFetchOutcome {
    Response {
        resp: reqwest::Response,
        status: StatusCode,
        offset: u64,
    },
    AlreadyComplete,
    Interrupted(ControlSignal),
}

struct StreamRequestCtx<'a> {
    url: &'a str,
    part_path: &'a std::path::Path,
    expected_size: u64,
    prior_bytes: u64,
}

struct StreamPumpCtx<'a> {
    job: &'a mut DownloadJob,
    file: &'a QuantFile,
    out_file: &'a mut File,
    written: &'a mut u64,
    prior_bytes: u64,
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
        let Some((part_path, initial_offset)) =
            prepare_part_offset(&job.target_dir, file, prior_bytes, tracker).await?
        else {
            return Ok(FileTransferStatus::Completed);
        };
        let url = self
            .client
            .resolve_download_url(&job.repo_id, &file.filename)?;
        let req_ctx = StreamRequestCtx {
            url: &url,
            part_path: &part_path,
            expected_size: file.size_bytes,
            prior_bytes,
        };
        let (resp, status, offset) = match self
            .request_file_stream(&req_ctx, initial_offset, tracker, signal_rx)
            .await?
        {
            RangeFetchOutcome::AlreadyComplete => return Ok(FileTransferStatus::Completed),
            RangeFetchOutcome::Interrupted(sig) => return Ok(FileTransferStatus::Interrupted(sig)),
            RangeFetchOutcome::Response {
                resp,
                status,
                offset,
            } => (resp, status, offset),
        };
        let response_etag = extract_strong_etag(resp.headers());
        let (mut out_file, mut written) =
            open_part_for_response(&url, status, &part_path, offset, prior_bytes, tracker).await?;
        if status == StatusCode::OK || response_etag.is_some() {
            write_part_etag(&part_path, response_etag.as_deref()).await;
        }
        let mut pump_ctx = StreamPumpCtx {
            job,
            file,
            out_file: &mut out_file,
            written: &mut written,
            prior_bytes,
        };
        let res = self
            .pump_response_stream(&mut pump_ctx, resp, tracker, signal_rx)
            .await;
        drop(out_file);
        if matches!(&res, Err(CoreError::Download(msg)) if msg.contains("size mismatch")) {
            remove_part_and_etag(&part_path).await;
        }
        res
    }

    async fn request_file_stream(
        &self,
        ctx: &StreamRequestCtx<'_>,
        mut offset: u64,
        tracker: &mut ProgressTracker,
        signal_rx: &mut watch::Receiver<Option<ControlSignal>>,
    ) -> Result<RangeFetchOutcome, CoreError> {
        let mut retried_from_zero = false;
        loop {
            let mut req = self
                .client
                .apply_auth(self.client.http_client().get(ctx.url));
            if offset > 0 {
                req = req.header(RANGE, format!("bytes={offset}-"));
                if let Some(etag) = read_part_etag(ctx.part_path).await {
                    req = req.header(IF_RANGE, etag);
                }
            }
            let resp = tokio::select! {
                sig = wait_signal(signal_rx) => return Ok(RangeFetchOutcome::Interrupted(sig)),
                res = req.send() => res.map_err(HubError::from)?,
            };
            let status = resp.status();
            if status == StatusCode::RANGE_NOT_SATISFIABLE
                && offset > 0
                && self
                    .is_416_already_complete(
                        ctx.part_path,
                        ctx.expected_size,
                        offset,
                        resp.headers(),
                    )
                    .await
            {
                return Ok(RangeFetchOutcome::AlreadyComplete);
            }
            let mismatch = (status == StatusCode::RANGE_NOT_SATISFIABLE
                || (status == StatusCode::PARTIAL_CONTENT
                    && !content_range_matches_offset(resp.headers(), offset)))
                && offset > 0;
            if mismatch && !retried_from_zero {
                remove_part_and_etag(ctx.part_path).await;
                tracker.reset_baseline(ctx.prior_bytes);
                offset = 0;
                retried_from_zero = true;
                continue;
            }
            if !matches!(status, StatusCode::OK | StatusCode::PARTIAL_CONTENT) {
                return Err(http_status_err(ctx.url, status, resp).await);
            }
            return Ok(RangeFetchOutcome::Response {
                resp,
                status,
                offset,
            });
        }
    }

    pub(crate) async fn is_416_already_complete(
        &self,
        part_path: &std::path::Path,
        expected_size: u64,
        offset: u64,
        headers: &reqwest::header::HeaderMap,
    ) -> bool {
        let disk_len = tokio::fs::symlink_metadata(part_path)
            .await
            .map_or(offset, |m| m.len());
        match parse_content_range_total(headers) {
            Some(remote_total) => disk_len == remote_total && disk_len == expected_size,
            None => disk_len == expected_size,
        }
    }

    async fn pump_response_stream(
        &self,
        ctx: &mut StreamPumpCtx<'_>,
        resp: reqwest::Response,
        tracker: &mut ProgressTracker,
        signal_rx: &mut watch::Receiver<Option<ControlSignal>>,
    ) -> Result<FileTransferStatus, CoreError> {
        let mut stream = resp.bytes_stream();
        loop {
            tokio::select! {
                biased;
                sig = wait_signal(signal_rx) => {
                    let _ = ctx.out_file.flush().await;
                    ctx.job.downloaded_bytes = ctx.prior_bytes.saturating_add(*ctx.written).min(ctx.job.total_bytes);
                    return Ok(FileTransferStatus::Interrupted(sig));
                }
                chunk = stream.next() => match chunk {
                    None => {
                        ctx.out_file.flush().await.map_err(HubError::Io)?;
                        return Ok(FileTransferStatus::Completed);
                    }
                    Some(Err(err)) => {
                        let _ = ctx.out_file.flush().await;
                        return Err(HubError::Http(err).into());
                    }
                    Some(Ok(bytes)) => {
                        let next_written = ctx.written.saturating_add(u64::try_from(bytes.len()).unwrap_or(0));
                        if next_written > ctx.file.size_bytes {
                            let _ = ctx.out_file.flush().await;
                            return Err(HubError::SizeMismatch {
                                filename: ctx.file.filename.clone(),
                                expected: ctx.file.size_bytes,
                                actual: next_written,
                            }.into());
                        }
                        ctx.out_file.write_all(&bytes).await.map_err(HubError::Io)?;
                        *ctx.written = next_written;
                        let current = ctx.prior_bytes.saturating_add(*ctx.written).min(ctx.job.total_bytes);
                        ctx.job.downloaded_bytes = current;
                        if let Some((speed_bps, eta_secs)) = tracker.maybe_sample(current, ctx.job.total_bytes) {
                            ctx.job.speed_bps = speed_bps;
                            ctx.job.eta_secs = eta_secs;
                            ctx.job.updated_at_unix_ms = now_unix_ms().max(ctx.job.created_at_unix_ms);
                            let _ = self.save_and_emit(ctx.job).await;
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

async fn http_status_err(url: &str, status: StatusCode, resp: reqwest::Response) -> CoreError {
    let raw = read_truncated_error_bytes(resp, MAX_ERROR_RESPONSE_BYTES).await;
    HubError::HttpStatus {
        status: status.as_u16(),
        endpoint: url.to_owned(),
        message: truncate_snippet(&raw, ERROR_SNIPPET_CHARS),
    }
    .into()
}
