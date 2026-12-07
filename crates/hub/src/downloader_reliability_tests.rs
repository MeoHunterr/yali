#![allow(clippy::too_many_lines)]

use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{CONTENT_RANGE, HeaderMap, HeaderValue};
use tokio::sync::Notify;
use yali_core::{CoreError, DownloadId, DownloadState, QuantFile, StorageRepository};

use crate::client::{HubClient, HubClientConfig};
use crate::downloader::DownloadManager;
use crate::downloader_tests::{TempTestDir, make_job, wait_for_terminal_state};
use crate::mock_server::{
    MemoryStorage, MockHfServer, MockReply, build_valid_gguf_bytes, sha256_hex,
};
use crate::transfer_io::parse_content_range_total;
use crate::verify::{resolve_etag_path, resolve_final_path, resolve_part_path};

fn single_file(name: &str, payload: &[u8]) -> Vec<QuantFile> {
    vec![QuantFile {
        filename: name.to_owned(),
        size_bytes: payload.len() as u64,
        sha256: Some(sha256_hex(payload)),
    }]
}

#[tokio::test]
async fn restore_persisted_transitions_queued_downloading_verifying_to_paused()
-> Result<(), Box<dyn Error>> {
    let temp = TempTestDir::create("restore_queued")?;
    let payload = build_valid_gguf_bytes(4_096);
    let storage: Arc<dyn StorageRepository> = Arc::new(MemoryStorage::default());

    for (id, quant, state) in [
        ("dl-queued", "Q4_K_M", DownloadState::Queued),
        ("dl-downloading", "Q5_K_M", DownloadState::Downloading),
        ("dl-verifying", "Q6_K", DownloadState::Verifying),
        ("dl-completed", "Q8_0", DownloadState::Completed),
    ] {
        let mut job = make_job(
            DownloadId::new(id)?,
            temp.path().to_path_buf(),
            single_file(&format!("{quant}.gguf"), &payload),
            false,
        );
        job.quant_label = quant.to_owned();
        job.state = state;
        storage.upsert_download(&job)?;
    }

    let client = HubClient::new(HubClientConfig::default())?;
    let manager = DownloadManager::new(client, Arc::clone(&storage));
    let restored = manager.restore_persisted().await?;
    assert_eq!(restored.len(), 4);

    for id in ["dl-queued", "dl-downloading", "dl-verifying"] {
        let dl_id = DownloadId::new(id)?;
        assert_eq!(
            manager.get_job(&dl_id).map(|j| j.state),
            Some(DownloadState::Paused),
            "expected {id} to restore as Paused"
        );
        assert_eq!(
            storage.get_download(&dl_id)?.map(|j| j.state),
            Some(DownloadState::Paused)
        );
    }
    assert_eq!(
        manager
            .get_job(&DownloadId::new("dl-completed")?)
            .map(|j| j.state),
        Some(DownloadState::Completed)
    );
    Ok(())
}

#[tokio::test]
async fn enqueue_rejects_duplicate_active_or_paused_downloads() -> Result<(), Box<dyn Error>> {
    let temp = TempTestDir::create("dup_guard")?;
    let payload = build_valid_gguf_bytes(4_096);
    let prefix_flushed = Arc::new(Notify::new());
    let routes = HashMap::from([(
        "/Qwen/Qwen2.5-7B-GGUF/resolve/main/model.gguf".to_owned(),
        VecDeque::from(vec![MockReply::HoldAfterPrefix {
            prefix: payload[..1_024].to_vec(),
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

    let first_id = DownloadId::new("dl-first")?;
    let files = single_file("model.gguf", &payload);
    manager
        .enqueue(make_job(
            first_id.clone(),
            temp.path().to_path_buf(),
            files.clone(),
            false,
        ))
        .await?;
    tokio::time::timeout(Duration::from_secs(3), prefix_flushed.notified()).await?;

    let dup_active = manager
        .enqueue(make_job(
            DownloadId::new("dl-dup-active")?,
            temp.path().to_path_buf(),
            files.clone(),
            false,
        ))
        .await;
    assert!(matches!(dup_active, Err(CoreError::Validation(_))));

    let mut same_file_diff_quant = make_job(
        DownloadId::new("dl-dup-file")?,
        temp.path().to_path_buf(),
        files.clone(),
        false,
    );
    same_file_diff_quant.quant_label = "Q4_K_S".to_owned();
    assert!(matches!(
        manager.enqueue(same_file_diff_quant).await,
        Err(CoreError::Validation(_))
    ));

    let _ = manager.pause(&first_id).await?;
    let dup_paused = manager
        .enqueue(make_job(
            DownloadId::new("dl-dup-paused")?,
            temp.path().to_path_buf(),
            files.clone(),
            false,
        ))
        .await;
    assert!(matches!(dup_paused, Err(CoreError::Validation(_))));

    let _ = manager.cancel(&first_id).await?;
    let retry = manager
        .enqueue(make_job(
            DownloadId::new("dl-after-cancel")?,
            temp.path().to_path_buf(),
            files,
            false,
        ))
        .await;
    assert!(retry.is_ok());
    let _ = manager.cancel(&DownloadId::new("dl-after-cancel")?).await?;
    Ok(())
}

#[tokio::test]
async fn etag_if_range_sent_on_resume_and_restarts_cleanly_on_etag_change()
-> Result<(), Box<dyn Error>> {
    let temp = TempTestDir::create("etag_if_range")?;
    let v1_payload = build_valid_gguf_bytes(6_144);
    let mut v2_payload = build_valid_gguf_bytes(6_144);
    let tail_idx = v2_payload.len() - 1;
    v2_payload[tail_idx] ^= 0xFF;
    let prefix_flushed = Arc::new(Notify::new());
    let routes = HashMap::from([(
        "/Qwen/Qwen2.5-7B-GGUF/resolve/main/etag.gguf".to_owned(),
        VecDeque::from(vec![
            MockReply::HoldAfterPrefixWithEtag {
                prefix: v1_payload[..2_048].to_vec(),
                total_len: v1_payload.len(),
                etag: "\"etag-v1\"".to_owned(),
                prefix_flushed: Arc::clone(&prefix_flushed),
            },
            MockReply::EtagRangeBlob {
                data: Arc::new(v2_payload.clone()),
                etag: "\"etag-v2\"".to_owned(),
            },
        ]),
    )]);
    let server = MockHfServer::start_routed(routes).await?;
    let storage: Arc<dyn StorageRepository> = Arc::new(MemoryStorage::default());
    let client = HubClient::new(HubClientConfig {
        base_url: server.base_url.clone(),
        ..HubClientConfig::default()
    })?;
    let manager = DownloadManager::new(client, storage);
    let mut events = manager.subscribe();

    let dl_id = DownloadId::new("dl-etag")?;
    let files = single_file("etag.gguf", &v2_payload);
    manager
        .enqueue(make_job(
            dl_id.clone(),
            temp.path().to_path_buf(),
            files,
            false,
        ))
        .await?;

    tokio::time::timeout(Duration::from_secs(3), prefix_flushed.notified()).await?;
    tokio::time::sleep(Duration::from_millis(25)).await;
    let _ = manager.pause(&dl_id).await?;

    let final_path = resolve_final_path(temp.path(), "etag.gguf")?;
    let part_path = resolve_part_path(&final_path);
    let etag_path = resolve_etag_path(&part_path);
    assert_eq!(std::fs::read_to_string(&etag_path)?, "\"etag-v1\"");

    let _ = manager.resume(&dl_id).await?;
    let (done, _) = wait_for_terminal_state(&mut events, &dl_id).await?;
    assert_eq!(done.state, DownloadState::Completed);
    assert_eq!(std::fs::read(&final_path)?, v2_payload);
    assert!(!etag_path.exists());

    let reqs = server.recorded().await;
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].header("range"), Some("bytes=2048-"));
    assert_eq!(reqs[1].header("if-range"), Some("\"etag-v1\""));
    Ok(())
}

#[tokio::test]
async fn http_416_recovers_cleanly_and_clear_completed_removes_deleted_model()
-> Result<(), Box<dyn Error>> {
    let temp = TempTestDir::create("http416")?;
    let payload = build_valid_gguf_bytes(4_096);
    let final_path = resolve_final_path(temp.path(), "recover416.gguf")?;
    let part_path = resolve_part_path(&final_path);
    std::fs::write(&part_path, &payload[..2_048])?;

    let routes = HashMap::from([(
        "/Qwen/Qwen2.5-7B-GGUF/resolve/main/recover416.gguf".to_owned(),
        VecDeque::from(vec![
            MockReply::RangeNotSatisfiable {
                total_len: payload.len(),
            },
            MockReply::RangeBlob {
                data: Arc::new(payload.clone()),
                chunk_size: 1_024,
                chunk_delay: Duration::ZERO,
            },
        ]),
    )]);
    let server = MockHfServer::start_routed(routes).await?;
    let storage: Arc<dyn StorageRepository> = Arc::new(MemoryStorage::default());
    let client = HubClient::new(HubClientConfig {
        base_url: server.base_url.clone(),
        ..HubClientConfig::default()
    })?;
    let manager = DownloadManager::new(client, Arc::clone(&storage));
    let mut events = manager.subscribe();

    let dl_id = DownloadId::new("dl-416")?;
    let files = single_file("recover416.gguf", &payload);
    manager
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

    let reqs = server.recorded().await;
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].header("range"), Some("bytes=2048-"));
    assert_eq!(reqs[1].header("range"), None);

    let removed = manager
        .clear_completed_for_model("Qwen/Qwen2.5-7B-GGUF:Q4_K_M", None)
        .await?;
    assert_eq!(removed, vec![dl_id.clone()]);
    assert!(manager.get_job(&dl_id).is_none());
    assert!(storage.get_download(&dl_id)?.is_none());

    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_RANGE, HeaderValue::from_static("bytes */4096"));
    assert_eq!(parse_content_range_total(&headers), Some(4_096));
    assert!(
        manager
            .is_416_already_complete(&final_path, 4_096, 4_096, &headers)
            .await
    );
    Ok(())
}
