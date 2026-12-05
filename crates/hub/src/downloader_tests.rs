use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::{Notify, broadcast};
use yali_core::{
    BackendKind, DownloadId, DownloadJob, DownloadState, QuantFile, StorageRepository,
};

use crate::client::{HubClient, HubClientConfig};
use crate::downloader::{DownloadEvent, DownloadManager};
use crate::mock_server::{
    MemoryStorage, MockHfServer, MockReply, build_secondary_gguf_bytes, build_valid_gguf_bytes,
    sha256_hex,
};
use crate::verify::{resolve_final_path, resolve_part_path};

pub(crate) struct TempTestDir {
    path: PathBuf,
}

impl TempTestDir {
    pub fn create(prefix: &str) -> Result<Self, std::io::Error> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0_u128, |d| d.as_nanos());
        let path =
            std::env::temp_dir().join(format!("yali_hub_{prefix}_{}_{nanos}", std::process::id()));
        std::fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempTestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

pub(crate) async fn wait_for_terminal_state(
    events: &mut broadcast::Receiver<DownloadEvent>,
    target_id: &DownloadId,
) -> Result<(DownloadJob, Option<yali_core::ModelDescriptor>), Box<dyn Error>> {
    let mut registered = None;
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(5), events.recv()).await??;
        match ev {
            DownloadEvent::ModelRegistered { download_id, model } if &download_id == target_id => {
                registered = Some(model);
            }
            DownloadEvent::Updated(job) if &job.id == target_id && job.state.is_terminal() => {
                return Ok((job, registered));
            }
            _ => {}
        }
    }
}

pub(crate) fn make_job(
    id: DownloadId,
    target_dir: PathBuf,
    files: Vec<QuantFile>,
    supports_reasoning: bool,
) -> DownloadJob {
    let total_bytes = files.iter().fold(0_u64, |acc, f| acc + f.size_bytes);
    DownloadJob {
        id,
        repo_id: "Qwen/Qwen2.5-7B-GGUF".to_owned(),
        quant_label: "Q4_K_M".to_owned(),
        target_dir,
        files,
        downloaded_bytes: 0,
        total_bytes,
        speed_bps: 0,
        eta_secs: None,
        state: DownloadState::Queued,
        error: None,
        supports_reasoning,
        created_at_unix_ms: 1_700_000_000_000,
        updated_at_unix_ms: 1_700_000_000_000,
    }
}

fn build_resume_routes(
    shard1: &[u8],
    shard2: &[u8],
    prefix_flushed: Arc<Notify>,
) -> HashMap<String, VecDeque<MockReply>> {
    HashMap::from([
        (
            "/Qwen/Qwen2.5-7B-GGUF/resolve/main/model-00001-of-00002.gguf".to_owned(),
            VecDeque::from(vec![
                MockReply::HoldAfterPrefix {
                    prefix: shard1[..2_048].to_vec(),
                    total_len: shard1.len(),
                    prefix_flushed,
                },
                MockReply::RangeBlob {
                    data: Arc::new(shard1.to_vec()),
                    chunk_size: 1_024,
                    chunk_delay: Duration::ZERO,
                },
            ]),
        ),
        (
            "/Qwen/Qwen2.5-7B-GGUF/resolve/main/model-00002-of-00002.gguf".to_owned(),
            VecDeque::from(vec![MockReply::RangeBlob {
                data: Arc::new(shard2.to_vec()),
                chunk_size: 1_024,
                chunk_delay: Duration::ZERO,
            }]),
        ),
    ])
}

fn make_shard_files(shard1: &[u8], shard2: &[u8]) -> Vec<QuantFile> {
    vec![
        QuantFile {
            filename: "model-00001-of-00002.gguf".to_owned(),
            size_bytes: shard1.len() as u64,
            sha256: Some(sha256_hex(shard1)),
        },
        QuantFile {
            filename: "model-00002-of-00002.gguf".to_owned(),
            size_bytes: shard2.len() as u64,
            sha256: Some(sha256_hex(shard2)),
        },
    ]
}

fn assert_registered_multishard(
    registered: Option<yali_core::ModelDescriptor>,
    expected_total_bytes: u64,
    storage: &Arc<dyn StorageRepository>,
) -> Result<(), Box<dyn Error>> {
    let model = registered.ok_or("expected ModelRegistered event")?;
    assert_eq!(
        (model.backend, model.supports_reasoning),
        (BackendKind::LlamaServerLocal, true)
    );
    assert_eq!(
        model.gguf.ok_or("missing gguf")?.file_size_bytes,
        expected_total_bytes
    );
    assert_eq!(storage.list_models()?.len(), 1);
    Ok(())
}

async fn spawn_resume_fixture(
    shard1: &[u8],
    shard2: &[u8],
    prefix_flushed: Arc<Notify>,
) -> Result<(MockHfServer, HubClient, Arc<dyn StorageRepository>), Box<dyn Error>> {
    let server =
        MockHfServer::start_routed(build_resume_routes(shard1, shard2, prefix_flushed)).await?;
    let storage: Arc<dyn StorageRepository> = Arc::new(MemoryStorage::default());
    storage.save_hf_token(Some("hf_gated_token"))?;
    let client = HubClient::new(HubClientConfig {
        base_url: server.base_url.clone(),
        ..HubClientConfig::default()
    })?;
    Ok((server, client, storage))
}

#[tokio::test]
async fn pause_preserves_part_and_resume_uses_http_206_then_registers_model()
-> Result<(), Box<dyn Error>> {
    let temp = TempTestDir::create("resume206")?;
    let shard1 = build_valid_gguf_bytes(6_144);
    let shard2 = build_secondary_gguf_bytes(4_096);
    let prefix_flushed = Arc::new(Notify::new());
    let (server, client, storage) =
        spawn_resume_fixture(&shard1, &shard2, prefix_flushed.clone()).await?;
    let manager = DownloadManager::new(client.clone(), Arc::clone(&storage));
    let _ = manager.restore_persisted().await?;

    let dl_id = DownloadId::new("dl-resume-206")?;
    let files = make_shard_files(&shard1, &shard2);
    let _ = manager
        .enqueue(make_job(
            dl_id.clone(),
            temp.path().to_path_buf(),
            files,
            true,
        ))
        .await?;

    tokio::time::timeout(Duration::from_secs(3), prefix_flushed.notified()).await?;
    tokio::time::sleep(Duration::from_millis(25)).await;
    let paused = manager.pause(&dl_id).await?;
    assert_eq!(
        (paused.state, paused.downloaded_bytes),
        (DownloadState::Paused, 2_048)
    );

    let shard1_final = resolve_final_path(temp.path(), "model-00001-of-00002.gguf")?;
    let shard1_part = resolve_part_path(&shard1_final);
    assert!(!shard1_final.exists() && std::fs::metadata(&shard1_part)?.len() == 2_048);

    let restarted = DownloadManager::new(client, Arc::clone(&storage));
    assert_eq!(
        restarted.restore_persisted().await?[0].state,
        DownloadState::Paused
    );
    let mut events = restarted.subscribe();
    let _ = restarted.resume(&dl_id).await?;
    let (completed, registered) = wait_for_terminal_state(&mut events, &dl_id).await?;
    assert_eq!(completed.state, DownloadState::Completed);
    assert!(!shard1_part.exists() && std::fs::read(&shard1_final)? == shard1);
    assert_registered_multishard(registered, (shard1.len() + shard2.len()) as u64, &storage)?;

    let reqs = server.recorded().await;
    assert_eq!(reqs[1].header("range"), Some("bytes=2048-"));
    assert_eq!(
        reqs[1].header("authorization"),
        Some("Bearer hf_gated_token")
    );
    Ok(())
}

#[tokio::test]
async fn resume_falls_back_cleanly_when_server_returns_200_instead_of_206()
-> Result<(), Box<dyn Error>> {
    let temp = TempTestDir::create("fallback200")?;
    let payload = build_valid_gguf_bytes(4_096);
    let final_path = resolve_final_path(temp.path(), "fallback.gguf")?;
    std::fs::write(resolve_part_path(&final_path), &payload[..1_500])?;

    let routes = HashMap::from([(
        "/Qwen/Qwen2.5-7B-GGUF/resolve/main/fallback.gguf".to_owned(),
        VecDeque::from(vec![MockReply::FullBlobIgnoreRange {
            data: Arc::new(payload.clone()),
        }]),
    )]);
    let server = MockHfServer::start_routed(routes).await?;
    let storage: Arc<dyn StorageRepository> = Arc::new(MemoryStorage::default());
    let client = HubClient::new(HubClientConfig {
        base_url: server.base_url.clone(),
        ..HubClientConfig::default()
    })?;
    let manager = DownloadManager::new(client, storage);
    let mut events = manager.subscribe();

    let dl_id = DownloadId::new("dl-fallback-200")?;
    let files = vec![QuantFile {
        filename: "fallback.gguf".to_owned(),
        size_bytes: payload.len() as u64,
        sha256: Some(sha256_hex(&payload)),
    }];
    let _ = manager
        .enqueue(make_job(
            dl_id.clone(),
            temp.path().to_path_buf(),
            files,
            false,
        ))
        .await?;

    let (done, _) = wait_for_terminal_state(&mut events, &dl_id).await?;
    assert_eq!(done.state, DownloadState::Completed);
    assert_eq!(std::fs::read(&final_path)?, payload);
    assert_eq!(
        server.recorded().await[0].header("range"),
        Some("bytes=1500-")
    );
    Ok(())
}
