use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Notify, broadcast};
use yali_core::{DownloadId, DownloadJob, DownloadState, QuantFile, StorageRepository};

use crate::client::{HubClient, HubClientConfig};
use crate::downloader::{DownloadEvent, DownloadManager, DownloadManagerConfig};
use crate::downloader_tests::{TempTestDir, make_job, wait_for_terminal_state};
use crate::mock_server::{
    MemoryStorage, MockHfServer, MockReply, build_valid_gguf_bytes, sha256_hex,
};
use crate::verify::{resolve_final_path, resolve_part_path};

#[tokio::test]
async fn sha256_mismatch_is_rejected_and_cleans_up_part() -> Result<(), Box<dyn Error>> {
    let temp = TempTestDir::create("bad_sha")?;
    let valid_gguf = build_valid_gguf_bytes(2_048);
    let wrong_hash = "0000000000000000000000000000000000000000000000000000000000000000";
    let routes = HashMap::from([(
        "/Qwen/Qwen2.5-7B-GGUF/resolve/main/corrupt.gguf".to_owned(),
        VecDeque::from(vec![MockReply::FullBlobIgnoreRange {
            data: Arc::new(valid_gguf.clone()),
        }]),
    )]);
    let server = MockHfServer::start_routed(routes).await?;
    let storage: Arc<dyn StorageRepository> = Arc::new(MemoryStorage::default());
    let client = HubClient::new(HubClientConfig {
        base_url: server.base_url.clone(),
        ..HubClientConfig::default()
    })?;
    let manager = DownloadManager::new(client, Arc::clone(&storage));
    let mut events = manager.subscribe();

    let id_sha = DownloadId::new("dl-bad-sha")?;
    let files = vec![QuantFile {
        filename: "corrupt.gguf".to_owned(),
        size_bytes: valid_gguf.len() as u64,
        sha256: Some(wrong_hash.to_owned()),
    }];
    let _ = manager
        .enqueue(make_job(
            id_sha.clone(),
            temp.path().to_path_buf(),
            files,
            false,
        ))
        .await?;
    let (failed_sha, _) = wait_for_terminal_state(&mut events, &id_sha).await?;
    assert_eq!(failed_sha.state, DownloadState::Failed);
    assert!(
        failed_sha
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("sha256 mismatch")
    );
    let corrupt_final = resolve_final_path(temp.path(), "corrupt.gguf")?;
    assert!(!corrupt_final.exists() && !resolve_part_path(&corrupt_final).exists());
    assert!(storage.list_models()?.is_empty());
    Ok(())
}

#[tokio::test]
async fn invalid_gguf_magic_is_rejected_even_when_sha256_matches() -> Result<(), Box<dyn Error>> {
    let temp = TempTestDir::create("bad_magic")?;
    let bad_magic = vec![b'X'; 1_024];
    let routes = HashMap::from([(
        "/Qwen/Qwen2.5-7B-GGUF/resolve/main/not_gguf.gguf".to_owned(),
        VecDeque::from(vec![MockReply::FullBlobIgnoreRange {
            data: Arc::new(bad_magic.clone()),
        }]),
    )]);
    let server = MockHfServer::start_routed(routes).await?;
    let storage: Arc<dyn StorageRepository> = Arc::new(MemoryStorage::default());
    let client = HubClient::new(HubClientConfig {
        base_url: server.base_url.clone(),
        ..HubClientConfig::default()
    })?;
    let manager = DownloadManager::new(client, Arc::clone(&storage));
    let mut events = manager.subscribe();

    let id_magic = DownloadId::new("dl-bad-magic")?;
    let files = vec![QuantFile {
        filename: "not_gguf.gguf".to_owned(),
        size_bytes: bad_magic.len() as u64,
        sha256: Some(sha256_hex(&bad_magic)),
    }];
    let _ = manager
        .enqueue(make_job(
            id_magic.clone(),
            temp.path().to_path_buf(),
            files,
            false,
        ))
        .await?;
    let (failed_magic, _) = wait_for_terminal_state(&mut events, &id_magic).await?;
    assert_eq!(failed_magic.state, DownloadState::Failed);
    assert!(storage.list_models()?.is_empty());
    Ok(())
}

#[tokio::test]
async fn cancel_mid_stream_removes_part_files_cleanly() -> Result<(), Box<dyn Error>> {
    let temp = TempTestDir::create("cancel")?;
    let payload = build_valid_gguf_bytes(8_192);
    let prefix_flushed = Arc::new(Notify::new());
    let routes = HashMap::from([(
        "/Qwen/Qwen2.5-7B-GGUF/resolve/main/cancel_me.gguf".to_owned(),
        VecDeque::from(vec![MockReply::HoldAfterPrefix {
            prefix: payload[..3_000].to_vec(),
            total_len: payload.len(),
            prefix_flushed: Arc::clone(&prefix_flushed),
        }]),
    )]);
    let server = MockHfServer::start_routed(routes).await?;
    let storage: Arc<dyn StorageRepository> = Arc::new(MemoryStorage::default());
    let client = HubClient::new(HubClientConfig {
        base_url: server.base_url.clone(),
        ..HubClientConfig::default()
    })?;
    let manager = DownloadManager::new(client, storage);

    let cancel_id = DownloadId::new("dl-cancel")?;
    let files = vec![QuantFile {
        filename: "cancel_me.gguf".to_owned(),
        size_bytes: payload.len() as u64,
        sha256: None,
    }];
    let _ = manager
        .enqueue(make_job(
            cancel_id.clone(),
            temp.path().to_path_buf(),
            files,
            false,
        ))
        .await?;

    tokio::time::timeout(Duration::from_secs(3), prefix_flushed.notified()).await?;
    tokio::time::sleep(Duration::from_millis(25)).await;
    let cancel_final = resolve_final_path(temp.path(), "cancel_me.gguf")?;
    assert!(resolve_part_path(&cancel_final).exists());

    let cancelled = manager.cancel(&cancel_id).await?;
    assert_eq!(cancelled.state, DownloadState::Cancelled);
    assert!(!resolve_part_path(&cancel_final).exists() && !cancel_final.exists());
    Ok(())
}

async fn collect_progress_ticks(
    events: &mut broadcast::Receiver<DownloadEvent>,
    target_id: &DownloadId,
) -> Result<Vec<DownloadJob>, Box<dyn Error>> {
    let mut ticks = Vec::new();
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(5), events.recv()).await??;
        if let DownloadEvent::Updated(job) = ev
            && &job.id == target_id
        {
            if job.state == DownloadState::Downloading && job.downloaded_bytes > 0 {
                ticks.push(job);
            } else if job.state.is_terminal() {
                assert_eq!(job.state, DownloadState::Completed);
                return Ok(ticks);
            }
        }
    }
}

#[tokio::test]
async fn progress_events_are_throttled_with_smoothed_speed_and_eta() -> Result<(), Box<dyn Error>> {
    let temp = TempTestDir::create("throttle")?;
    let payload = build_valid_gguf_bytes(8_192);
    let routes = HashMap::from([(
        "/Qwen/Qwen2.5-7B-GGUF/resolve/main/throttled.gguf".to_owned(),
        VecDeque::from(vec![MockReply::RangeBlob {
            data: Arc::new(payload.clone()),
            chunk_size: 1_024,
            chunk_delay: Duration::from_millis(35),
        }]),
    )]);
    let server = MockHfServer::start_routed(routes).await?;
    let storage: Arc<dyn StorageRepository> = Arc::new(MemoryStorage::default());
    let client = HubClient::new(HubClientConfig {
        base_url: server.base_url.clone(),
        ..HubClientConfig::default()
    })?;
    let manager = DownloadManager::with_config(
        client,
        storage,
        DownloadManagerConfig {
            progress_interval: Duration::from_millis(125),
        },
    );

    let mut events = manager.subscribe();
    let throttle_id = DownloadId::new("dl-throttle")?;
    let files = vec![QuantFile {
        filename: "throttled.gguf".to_owned(),
        size_bytes: payload.len() as u64,
        sha256: Some(sha256_hex(&payload)),
    }];
    let _ = manager
        .enqueue(make_job(
            throttle_id.clone(),
            temp.path().to_path_buf(),
            files,
            false,
        ))
        .await?;

    let ticks = collect_progress_ticks(&mut events, &throttle_id).await?;
    assert!(!ticks.is_empty() && ticks.len() <= 4);
    assert!(
        ticks
            .iter()
            .any(|j| j.speed_bps > 0 && j.eta_secs.is_some())
    );
    Ok(())
}
