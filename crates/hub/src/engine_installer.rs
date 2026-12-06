use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::header::{ACCEPT, USER_AGENT};
use tokio::sync::broadcast;
use yali_core::{
    CoreError, EngineBackend, EngineInstallPhase, EngineInstallProgress, HardwareProfile,
    StorageRepository, TargetOs,
};

use crate::engine_archive::extract_into_staging_dir;
pub use crate::engine_archive::{
    extract_engine_archive, is_engine_runtime_artifact, is_llama_server_binary,
    sanitize_archive_path, sanitize_symlink_target,
};
use crate::engine_archive_stage::{StagingDirGuard, promote_staging_dir};
use crate::engine_download::{
    MAX_ARCHIVE_DOWNLOAD_BYTES, download_and_verify_archive, engine_redirect_policy,
    sanitize_asset_filename, sanitize_release_tag, validate_engine_url,
};
pub use crate::engine_matcher::{
    GithubRelease, GithubReleaseAsset, MatchedReleaseAsset, match_release_asset,
    select_release_asset, verify_llama_server_binary,
};
use crate::engine_matcher::{
    ReleaseApiPayload, derive_releases_list_url, match_single_backend, merge_release_candidates,
};
use crate::error::HubError;
use crate::http::{
    DEFAULT_CONNECT_TIMEOUT, DEFAULT_READ_TIMEOUT, YALI_USER_AGENT,
    build_http_client_with_redirect, decode_json_response,
};
use crate::transfer_io::ensure_not_symlink_async;

pub const DEFAULT_LLAMA_RELEASES_LATEST_URL: &str =
    "https://api.github.com/repos/ggml-org/llama.cpp/releases/latest";
pub const DEFAULT_LLAMA_RELEASES_LIST_URL: &str =
    "https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=5";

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
        validate_engine_url(&config.releases_url)?;
        let http = build_http_client_with_redirect(
            DEFAULT_CONNECT_TIMEOUT,
            DEFAULT_READ_TIMEOUT,
            engine_redirect_policy(),
        )?;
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
        match self
            .fetch_release_payload(&self.config.releases_url)
            .await?
        {
            ReleaseApiPayload::Single(release) => Ok(release),
            ReleaseApiPayload::List(mut list) => {
                list.retain(|r| !r.draft);
                list.into_iter().next().ok_or_else(|| CoreError::NotFound {
                    entity: "engine_release".to_owned(),
                    id: self.config.releases_url.clone(),
                })
            }
        }
    }

    pub async fn fetch_recent_releases(&self) -> Result<Vec<GithubRelease>, CoreError> {
        let url = derive_releases_list_url(&self.config.releases_url)
            .unwrap_or_else(|| self.config.releases_url.clone());
        match self.fetch_release_payload(&url).await? {
            ReleaseApiPayload::List(list) => Ok(list),
            ReleaseApiPayload::Single(release) => Ok(vec![release]),
        }
    }

    async fn fetch_release_payload(&self, url: &str) -> Result<ReleaseApiPayload, CoreError> {
        validate_engine_url(url)?;
        let resp = self
            .http
            .get(url)
            .header(ACCEPT, "application/vnd.github+json")
            .header(USER_AGENT, YALI_USER_AGENT)
            .send()
            .await
            .map_err(HubError::from)?;
        decode_json_response(resp, url, false).await
    }

    async fn resolve_release_and_asset(
        &self,
        hardware: Option<&HardwareProfile>,
        preferred: Option<EngineBackend>,
    ) -> Result<(GithubRelease, MatchedReleaseAsset), CoreError> {
        let os = self.config.target_os;
        let primary = EngineBackend::candidate_order(hardware, preferred)
            .into_iter()
            .next();
        let fallback_url = derive_releases_list_url(&self.config.releases_url);

        match self.fetch_release_payload(&self.config.releases_url).await {
            Ok(ReleaseApiPayload::List(releases)) => {
                select_release_asset(&releases, os, hardware, preferred)
            }
            Ok(ReleaseApiPayload::Single(latest)) => {
                if !latest.draft
                    && let Some(top) = primary
                    && let Some(matched) = match_single_backend(&latest.assets, os, top)
                {
                    return Ok((latest, matched));
                }
                // GitHub `/releases/latest` flips immediately on tag creation while CI is still
                // uploading `ubuntu-vulkan-x64`; fall back to `/releases?per_page=5` before failing.
                if let Some(list_url) = fallback_url
                    && let Ok(ReleaseApiPayload::List(recent)) =
                        self.fetch_release_payload(&list_url).await
                {
                    let combined = merge_release_candidates(latest, recent);
                    return select_release_asset(&combined, os, hardware, preferred);
                }
                select_release_asset(&[latest], os, hardware, preferred)
            }
            Err(err) => {
                if let Some(list_url) = fallback_url
                    && let Ok(ReleaseApiPayload::List(recent)) =
                        self.fetch_release_payload(&list_url).await
                {
                    return select_release_asset(&recent, os, hardware, preferred);
                }
                Err(err)
            }
        }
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
        let (release, matched) = self.resolve_release_and_asset(hardware, preferred).await?;
        let tag = sanitize_release_tag(&release.tag_name);
        let (mut staging, rel_binary) = self
            .download_and_extract_staged(&release.tag_name, &tag, &matched)
            .await?;

        self.emit(progress_frame(
            EngineInstallPhase::Verifying,
            matched.resolved_backend,
            Some(release.tag_name.clone()),
            Some(matched.asset.name.clone()),
        ));
        let staged_bin = staging.path().join(&rel_binary);
        let version = verify_llama_server_binary(&staged_bin, self.config.verify_timeout).await?;

        let dest_dir = self
            .config
            .install_root
            .join(format!("{tag}-{}", matched.resolved_backend));
        let dest_for_promote = dest_dir.clone();
        tokio::task::spawn_blocking(move || promote_staging_dir(&mut staging, &dest_for_promote))
            .await
            .map_err(|e| HubError::TaskJoin(e.to_string()))??;
        let final_binary = dest_dir.join(rel_binary);

        self.persist_and_complete(&release.tag_name, &matched, &final_binary, version)
            .await?;
        Ok(final_binary)
    }

    async fn download_and_extract_staged(
        &self,
        release_tag: &str,
        tag: &str,
        matched: &MatchedReleaseAsset,
    ) -> Result<(StagingDirGuard, PathBuf), CoreError> {
        let safe_asset_name = sanitize_asset_filename(&matched.asset.name)?;
        tokio::fs::create_dir_all(&self.config.install_root)
            .await
            .map_err(HubError::Io)?;
        ensure_not_symlink_async(&self.config.install_root).await?;

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let temp_archive = self.config.install_root.join(format!(
            ".{tag}-{}-{stamp}-{safe_asset_name}.archive.part",
            std::process::id()
        ));
        download_and_verify_archive(
            &self.http,
            matched,
            &temp_archive,
            self.config.progress_interval,
            MAX_ARCHIVE_DOWNLOAD_BYTES,
            |downloaded, total, bps| {
                self.emit_download_progress(release_tag, matched, downloaded, total, bps);
            },
        )
        .await?;

        self.emit(progress_frame(
            EngineInstallPhase::Extracting,
            matched.resolved_backend,
            Some(release_tag.to_owned()),
            Some(matched.asset.name.clone()),
        ));
        let install_root = self.config.install_root.clone();
        let archive_for_extract = temp_archive.clone();
        let asset_name = matched.asset.name.clone();
        let staging_prefix = format!("staging-{tag}-{}", matched.resolved_backend);
        let staged_res = tokio::task::spawn_blocking(move || {
            extract_into_staging_dir(
                &archive_for_extract,
                &asset_name,
                &install_root,
                &staging_prefix,
            )
        })
        .await
        .map_err(|e| HubError::TaskJoin(e.to_string()))?;
        let _ = tokio::fs::remove_file(&temp_archive).await;
        staged_res
    }

    async fn persist_and_complete(
        &self,
        release_tag: &str,
        matched: &MatchedReleaseAsset,
        binary_path: &std::path::Path,
        version: String,
    ) -> Result<(), CoreError> {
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
