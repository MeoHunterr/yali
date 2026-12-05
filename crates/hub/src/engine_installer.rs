use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use reqwest::header::{ACCEPT, HeaderValue, USER_AGENT};
use tokio::fs::File;
use tokio::io::AsyncWriteExt;
use tokio::sync::broadcast;
use yali_core::{
    CoreError, EngineBackend, EngineInstallPhase, EngineInstallProgress, HardwareProfile,
    StorageRepository, TargetOs,
};

pub use crate::engine_archive::{
    extract_engine_archive, is_engine_runtime_artifact, is_llama_server_binary,
    sanitize_archive_path, sanitize_symlink_target,
};
pub use crate::engine_matcher::{
    GithubRelease, GithubReleaseAsset, MatchedReleaseAsset, match_release_asset,
    verify_llama_server_binary,
};
use crate::error::HubError;

pub const DEFAULT_LLAMA_RELEASES_LATEST_URL: &str =
    "https://api.github.com/repos/ggml-org/llama.cpp/releases/latest";

const PROGRESS_CHANNEL_CAPACITY: usize = 128;

#[derive(Debug, Clone)]
pub struct EngineInstallerConfig {
    pub releases_url: String,
    pub install_root: PathBuf,
    pub progress_interval: Duration,
    pub verify_timeout: Duration,
    pub target_os: TargetOs,
}

impl EngineInstallerConfig {
    pub fn new(install_root: impl Into<PathBuf>) -> Self {
        Self {
            releases_url: DEFAULT_LLAMA_RELEASES_LATEST_URL.to_owned(),
            install_root: install_root.into(),
            progress_interval: Duration::from_millis(100),
            verify_timeout: Duration::from_secs(10),
            target_os: TargetOs::current(),
        }
    }
}

#[derive(Clone)]
pub struct EngineInstaller {
    http: reqwest::Client,
    config: EngineInstallerConfig,
    storage: Arc<dyn StorageRepository>,
    events_tx: broadcast::Sender<EngineInstallProgress>,
}

impl EngineInstaller {
    pub fn new(
        config: EngineInstallerConfig,
        storage: Arc<dyn StorageRepository>,
    ) -> Result<Self, CoreError> {
        if config.releases_url.trim().is_empty() {
            return Err(CoreError::Validation(
                "engine releases_url must not be empty".to_owned(),
            ));
        }
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .user_agent(HeaderValue::from_static("yali-hub/0.1"))
            .build()
            .map_err(HubError::from)?;
        let (events_tx, _) = broadcast::channel(PROGRESS_CHANNEL_CAPACITY);
        Ok(Self {
            http,
            config,
            storage,
            events_tx,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EngineInstallProgress> {
        self.events_tx.subscribe()
    }

    pub async fn fetch_latest_release(&self) -> Result<GithubRelease, CoreError> {
        let resp = self
            .http
            .get(&self.config.releases_url)
            .header(ACCEPT, "application/vnd.github+json")
            .header(USER_AGENT, "yali-hub/0.1")
            .send()
            .await
            .map_err(HubError::from)?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(HubError::HttpStatus {
                status: status.as_u16(),
                endpoint: self.config.releases_url.clone(),
                message: body,
            }
            .into());
        }
        resp.json::<GithubRelease>()
            .await
            .map_err(|e| HubError::from(e).into())
    }

    pub async fn install(
        &self,
        hardware: Option<&HardwareProfile>,
        preferred: Option<EngineBackend>,
    ) -> Result<PathBuf, CoreError> {
        let initial_backend = preferred.unwrap_or_else(|| EngineBackend::recommended_for(hardware));
        self.emit(progress_frame(
            EngineInstallPhase::ResolvingRelease,
            initial_backend,
            None,
            None,
        ));

        match self.run_install_pipeline(hardware, preferred).await {
            Ok(path) => Ok(path),
            Err(err) => {
                let mut failed =
                    progress_frame(EngineInstallPhase::Failed, initial_backend, None, None);
                failed.error = Some(err.to_string());
                self.emit(failed);
                Err(err)
            }
        }
    }

    async fn run_install_pipeline(
        &self,
        hardware: Option<&HardwareProfile>,
        preferred: Option<EngineBackend>,
    ) -> Result<PathBuf, CoreError> {
        let release = self.fetch_latest_release().await?;
        let matched =
            match_release_asset(&release.assets, self.config.target_os, hardware, preferred)?;
        let tag = sanitize_release_tag(&release.tag_name);
        tokio::fs::create_dir_all(&self.config.install_root)
            .await
            .map_err(HubError::Io)?;

        let temp_archive = self
            .config
            .install_root
            .join(format!(".{tag}-{}.archive.part", matched.asset.name));
        self.download_archive(&release.tag_name, &matched, &temp_archive)
            .await?;

        self.emit(progress_frame(
            EngineInstallPhase::Extracting,
            matched.resolved_backend,
            Some(release.tag_name.clone()),
            Some(matched.asset.name.clone()),
        ));
        let dest_dir = self
            .config
            .install_root
            .join(format!("{tag}-{}", matched.resolved_backend));
        let archive_for_extract = temp_archive.clone();
        let asset_name = matched.asset.name.clone();
        let extracted_res = tokio::task::spawn_blocking(move || {
            extract_engine_archive(&archive_for_extract, &asset_name, &dest_dir)
        })
        .await
        .map_err(|e| HubError::TaskJoin(e.to_string()))?;
        let _ = tokio::fs::remove_file(&temp_archive).await;
        let binary_path = extracted_res?;

        self.verify_and_persist(&release.tag_name, &matched, &binary_path)
            .await?;
        Ok(binary_path)
    }

    async fn download_archive(
        &self,
        release_tag: &str,
        matched: &MatchedReleaseAsset,
        dest_file: &Path,
    ) -> Result<(), CoreError> {
        let resp = self
            .http
            .get(&matched.asset.browser_download_url)
            .header(USER_AGENT, "yali-hub/0.1")
            .send()
            .await
            .map_err(HubError::from)?;
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            return Err(HubError::HttpStatus {
                status,
                endpoint: matched.asset.browser_download_url.clone(),
                message: body,
            }
            .into());
        }
        let total = resp
            .content_length()
            .or((matched.asset.size > 0).then_some(matched.asset.size));
        let mut out = File::create(dest_file).await.map_err(HubError::Io)?;
        self.stream_archive_bytes(release_tag, matched, resp, &mut out, total)
            .await
    }

    async fn stream_archive_bytes(
        &self,
        release_tag: &str,
        matched: &MatchedReleaseAsset,
        resp: reqwest::Response,
        out: &mut File,
        total: Option<u64>,
    ) -> Result<(), CoreError> {
        let mut stream = resp.bytes_stream();
        let mut downloaded = 0_u64;
        let mut last_emit = Instant::now();
        let mut last_bytes = 0_u64;

        self.emit_download_progress(release_tag, matched, 0, total, 0);
        while let Some(chunk_res) = stream.next().await {
            let bytes = chunk_res.map_err(HubError::Http)?;
            out.write_all(&bytes).await.map_err(HubError::Io)?;
            downloaded = downloaded.saturating_add(u64::try_from(bytes.len()).unwrap_or(0));

            let elapsed = last_emit.elapsed();
            if elapsed >= self.config.progress_interval {
                let delta = downloaded.saturating_sub(last_bytes);
                let bps = ((delta as f64) / elapsed.as_secs_f64().max(1e-6)).round() as u64;
                self.emit_download_progress(release_tag, matched, downloaded, total, bps);
                last_emit = Instant::now();
                last_bytes = downloaded;
            }
        }
        out.flush().await.map_err(HubError::Io)?;
        self.emit_download_progress(release_tag, matched, downloaded, total, 0);
        Ok(())
    }

    async fn verify_and_persist(
        &self,
        release_tag: &str,
        matched: &MatchedReleaseAsset,
        binary_path: &Path,
    ) -> Result<(), CoreError> {
        self.emit(progress_frame(
            EngineInstallPhase::Verifying,
            matched.resolved_backend,
            Some(release_tag.to_owned()),
            Some(matched.asset.name.clone()),
        ));
        let version = verify_llama_server_binary(binary_path, self.config.verify_timeout).await?;
        let path_str = binary_path
            .to_str()
            .ok_or_else(|| CoreError::Validation("installed binary path is not utf-8".to_owned()))?
            .to_owned();

        let storage = Arc::clone(&self.storage);
        let to_store = path_str.clone();
        tokio::task::spawn_blocking(move || storage.save_llama_binary_path(Some(&to_store)))
            .await
            .map_err(|e| HubError::TaskJoin(e.to_string()))??;

        let mut done = progress_frame(
            EngineInstallPhase::Completed,
            matched.resolved_backend,
            Some(release_tag.to_owned()),
            Some(matched.asset.name.clone()),
        );
        done.installed_binary_path = Some(path_str);
        done.version_output = Some(version);
        self.emit(done);
        Ok(())
    }

    fn emit_download_progress(
        &self,
        release_tag: &str,
        matched: &MatchedReleaseAsset,
        downloaded: u64,
        total: Option<u64>,
        speed_bps: u64,
    ) {
        let mut frame = progress_frame(
            EngineInstallPhase::Downloading,
            matched.resolved_backend,
            Some(release_tag.to_owned()),
            Some(matched.asset.name.clone()),
        );
        frame.downloaded_bytes = downloaded;
        frame.total_bytes = total;
        frame.speed_bps = speed_bps;
        self.emit(frame);
    }

    fn emit(&self, progress: EngineInstallProgress) {
        let _ = self.events_tx.send(progress);
    }
}

fn sanitize_release_tag(raw: &str) -> String {
    let filtered: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(48)
        .collect();
    if filtered.is_empty() {
        "latest".to_owned()
    } else {
        filtered
    }
}

fn progress_frame(
    phase: EngineInstallPhase,
    backend: EngineBackend,
    release_tag: Option<String>,
    asset_name: Option<String>,
) -> EngineInstallProgress {
    EngineInstallProgress {
        phase,
        release_tag,
        asset_name,
        backend,
        downloaded_bytes: 0,
        total_bytes: None,
        speed_bps: 0,
        installed_binary_path: None,
        version_output: None,
        error: None,
    }
}
