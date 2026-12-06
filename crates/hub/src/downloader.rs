use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::{broadcast, watch};
use yali_core::{
    CoreError, DownloadId, DownloadJob, DownloadState, HubModelSummary, ModelCapability,
    ModelDescriptor, QuantOption, StorageRepository,
};

use crate::client::HubClient;
use crate::error::HubError;
use crate::verify::{remove_part_files, resolve_final_path};

pub const DEFAULT_PROGRESS_INTERVAL: Duration = Duration::from_millis(125);
const EVENT_CHANNEL_CAPACITY: usize = 256;

#[derive(Debug, Clone, Copy)]
pub struct DownloadManagerConfig {
    pub progress_interval: Duration,
}

impl Default for DownloadManagerConfig {
    fn default() -> Self {
        Self {
            progress_interval: DEFAULT_PROGRESS_INTERVAL,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadEvent {
    Updated(DownloadJob),
    ModelRegistered {
        download_id: DownloadId,
        model: ModelDescriptor,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ControlSignal {
    Pause,
    Cancel,
}

pub(crate) struct ActiveTask {
    pub signal_tx: watch::Sender<Option<ControlSignal>>,
    pub done_rx: watch::Receiver<bool>,
}

#[derive(Clone)]
pub struct DownloadManager {
    pub(crate) client: HubClient,
    pub(crate) storage: Arc<dyn StorageRepository>,
    pub(crate) progress_interval: Duration,
    pub(crate) jobs: Arc<Mutex<HashMap<DownloadId, DownloadJob>>>,
    pub(crate) active: Arc<Mutex<HashMap<DownloadId, ActiveTask>>>,
    pub(crate) events_tx: broadcast::Sender<DownloadEvent>,
}

impl DownloadManager {
    pub fn new(client: HubClient, storage: Arc<dyn StorageRepository>) -> Self {
        Self::with_config(client, storage, DownloadManagerConfig::default())
    }

    pub fn with_config(
        client: HubClient,
        storage: Arc<dyn StorageRepository>,
        config: DownloadManagerConfig,
    ) -> Self {
        let (events_tx, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        Self {
            client,
            storage,
            progress_interval: config.progress_interval,
            jobs: Arc::new(Mutex::new(HashMap::new())),
            active: Arc::new(Mutex::new(HashMap::new())),
            events_tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DownloadEvent> {
        self.events_tx.subscribe()
    }

    pub fn get_job(&self, id: &DownloadId) -> Option<DownloadJob> {
        lock_or_recover(&self.jobs).get(id).cloned()
    }

    pub fn list_jobs(&self) -> Vec<DownloadJob> {
        let mut out: Vec<DownloadJob> = lock_or_recover(&self.jobs).values().cloned().collect();
        out.sort_by(|a, b| {
            b.created_at_unix_ms
                .cmp(&a.created_at_unix_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        out
    }

    pub async fn restore_persisted(&self) -> Result<Vec<DownloadJob>, CoreError> {
        let storage = Arc::clone(&self.storage);
        let (token, mut stored_jobs) = tokio::task::spawn_blocking(move || {
            let token = storage.load_hf_token()?;
            let mut jobs = storage.list_downloads()?;
            let now = now_unix_ms();
            for job in &mut jobs {
                if matches!(
                    job.state,
                    DownloadState::Queued | DownloadState::Downloading | DownloadState::Verifying
                ) {
                    job.state = DownloadState::Paused;
                    job.speed_bps = 0;
                    job.eta_secs = None;
                    job.updated_at_unix_ms = now.max(job.created_at_unix_ms);
                    storage.upsert_download(job)?;
                }
            }
            Ok::<_, CoreError>((token, jobs))
        })
        .await
        .map_err(|e| HubError::TaskJoin(e.to_string()))??;

        if self.client.hf_token().is_none() && token.is_some() {
            self.client.set_hf_token(token);
        }
        {
            let mut map = lock_or_recover(&self.jobs);
            for job in &stored_jobs {
                map.insert(job.id.clone(), job.clone());
            }
        }
        stored_jobs.sort_by_key(|a| std::cmp::Reverse(a.created_at_unix_ms));
        Ok(stored_jobs)
    }

    pub async fn start_quant_download(
        &self,
        id: DownloadId,
        summary: &HubModelSummary,
        option: &QuantOption,
        target_dir: PathBuf,
    ) -> Result<DownloadJob, CoreError> {
        let supports_reasoning = summary.capabilities.contains(&ModelCapability::Reasoning);
        let job = DownloadJob::from_quant_option(
            id,
            summary.repo_id.clone(),
            option,
            target_dir,
            supports_reasoning,
            now_unix_ms(),
        )?;
        self.enqueue(job).await
    }

    pub async fn enqueue(&self, mut job: DownloadJob) -> Result<DownloadJob, CoreError> {
        job.validate()?;
        job.state = DownloadState::Queued;
        job.speed_bps = 0;
        job.eta_secs = None;
        job.error = None;
        job.updated_at_unix_ms = now_unix_ms().max(job.created_at_unix_ms);

        {
            let mut jobs = lock_or_recover(&self.jobs);
            if let Some(existing) = jobs.values().find(|existing| {
                !existing.state.is_terminal() && is_same_download_target(existing, &job)
            }) {
                return Err(CoreError::Validation(format!(
                    "download already {} for {}:{}",
                    existing.state, existing.repo_id, existing.quant_label
                )));
            }
            jobs.insert(job.id.clone(), job.clone());
        }

        if let Err(err) = self.save_and_emit(&job).await {
            lock_or_recover(&self.jobs).remove(&job.id);
            return Err(err);
        }
        self.spawn_worker(job.clone());
        Ok(job)
    }

    pub async fn clear_completed_for_model(
        &self,
        model_id: &str,
        model_location: Option<&str>,
    ) -> Result<Vec<DownloadId>, CoreError> {
        let model_id_owned = model_id.to_owned();
        let location_owned = model_location.map(str::to_owned);
        let storage = Arc::clone(&self.storage);
        let db_removed = tokio::task::spawn_blocking(move || {
            let stored = storage.list_downloads()?;
            let mut removed = Vec::new();
            for job in stored {
                if job.state == DownloadState::Completed
                    && job_matches_model(&job, &model_id_owned, location_owned.as_deref())
                {
                    storage.delete_download(&job.id)?;
                    removed.push(job.id);
                }
            }
            Ok::<_, CoreError>(removed)
        })
        .await
        .map_err(|e| HubError::TaskJoin(e.to_string()))??;

        let mut jobs = lock_or_recover(&self.jobs);
        let mut removed = db_removed;
        let mem_ids: Vec<DownloadId> = jobs
            .values()
            .filter(|job| {
                job.state == DownloadState::Completed
                    && job_matches_model(job, model_id, model_location)
            })
            .map(|job| job.id.clone())
            .collect();
        for id in mem_ids {
            jobs.remove(&id);
            if !removed.contains(&id) {
                removed.push(id);
            }
        }
        Ok(removed)
    }

    pub async fn pause(&self, id: &DownloadId) -> Result<DownloadJob, CoreError> {
        if let Some((sig_tx, mut done_rx)) = self.active_handle(id) {
            let _ = sig_tx.send(Some(ControlSignal::Pause));
            let _ = done_rx.wait_for(|&done| done).await;
            return self.require_job(id).await;
        }
        let mut job = self.require_job(id).await?;
        if job.state == DownloadState::Queued {
            job.state = DownloadState::Paused;
            job.speed_bps = 0;
            job.eta_secs = None;
            job.updated_at_unix_ms = now_unix_ms().max(job.created_at_unix_ms);
            self.save_and_emit(&job).await?;
        }
        Ok(job)
    }

    pub async fn resume(&self, id: &DownloadId) -> Result<DownloadJob, CoreError> {
        if self.active_handle(id).is_some() {
            return self.require_job(id).await;
        }
        let mut job = self.require_job(id).await?;
        if !job.state.is_resumable() {
            return Err(CoreError::Validation(format!(
                "download {} in state {} cannot be resumed",
                job.id, job.state
            )));
        }
        job.state = DownloadState::Queued;
        job.error = None;
        job.speed_bps = 0;
        job.eta_secs = None;
        job.updated_at_unix_ms = now_unix_ms().max(job.created_at_unix_ms);

        self.save_and_emit(&job).await?;
        self.spawn_worker(job.clone());
        Ok(job)
    }

    pub async fn cancel(&self, id: &DownloadId) -> Result<DownloadJob, CoreError> {
        if let Some((sig_tx, mut done_rx)) = self.active_handle(id) {
            let _ = sig_tx.send(Some(ControlSignal::Cancel));
            let _ = done_rx.wait_for(|&done| done).await;
            return self.require_job(id).await;
        }
        let mut job = self.require_job(id).await?;
        remove_part_files(&job).await;
        job.state = DownloadState::Cancelled;
        job.downloaded_bytes = 0;
        job.speed_bps = 0;
        job.eta_secs = None;
        job.updated_at_unix_ms = now_unix_ms().max(job.created_at_unix_ms);
        self.save_and_emit(&job).await?;
        Ok(job)
    }

    pub(crate) fn spawn_worker(&self, job: DownloadJob) {
        let (signal_tx, signal_rx) = watch::channel(None);
        let (done_tx, done_rx) = watch::channel(false);
        let job_id = job.id.clone();
        lock_or_recover(&self.active).insert(job_id.clone(), ActiveTask { signal_tx, done_rx });
        let mgr = self.clone();
        tokio::spawn(async move {
            mgr.run_job(job, signal_rx).await;
            lock_or_recover(&mgr.active).remove(&job_id);
            let _ = done_tx.send(true);
        });
    }

    pub(crate) fn active_handle(
        &self,
        id: &DownloadId,
    ) -> Option<(watch::Sender<Option<ControlSignal>>, watch::Receiver<bool>)> {
        lock_or_recover(&self.active)
            .get(id)
            .map(|entry| (entry.signal_tx.clone(), entry.done_rx.clone()))
    }

    pub(crate) async fn require_job(&self, id: &DownloadId) -> Result<DownloadJob, CoreError> {
        if let Some(found) = self.get_job(id) {
            return Ok(found);
        }
        let storage = Arc::clone(&self.storage);
        let lookup_id = id.clone();
        let stored = tokio::task::spawn_blocking(move || storage.get_download(&lookup_id))
            .await
            .map_err(|e| HubError::TaskJoin(e.to_string()))??;
        if let Some(job) = stored {
            lock_or_recover(&self.jobs).insert(job.id.clone(), job.clone());
            return Ok(job);
        }
        Err(CoreError::NotFound {
            entity: "download".to_owned(),
            id: id.to_string(),
        })
    }

    pub(crate) async fn save_and_emit(&self, job: &DownloadJob) -> Result<(), CoreError> {
        lock_or_recover(&self.jobs).insert(job.id.clone(), job.clone());
        let storage = Arc::clone(&self.storage);
        let snapshot = job.clone();
        tokio::task::spawn_blocking(move || storage.upsert_download(&snapshot))
            .await
            .map_err(|e| HubError::TaskJoin(e.to_string()))??;
        let _ = self.events_tx.send(DownloadEvent::Updated(job.clone()));
        Ok(())
    }
}

fn is_same_download_target(a: &DownloadJob, b: &DownloadJob) -> bool {
    if a.repo_id != b.repo_id {
        return false;
    }
    if a.quant_label == b.quant_label {
        return true;
    }
    a.files
        .iter()
        .any(|af| b.files.iter().any(|bf| af.filename == bf.filename))
}

fn job_matches_model(job: &DownloadJob, model_id: &str, model_location: Option<&str>) -> bool {
    if format!("{}:{}", job.repo_id, job.quant_label) == model_id {
        return true;
    }
    let Some(loc) = model_location else {
        return false;
    };
    job.files.iter().any(|file| {
        resolve_final_path(&job.target_dir, &file.filename)
            .is_ok_and(|path| path.to_string_lossy() == loc)
    })
}

pub(crate) fn lock_or_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

pub(crate) fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0_i64, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}
