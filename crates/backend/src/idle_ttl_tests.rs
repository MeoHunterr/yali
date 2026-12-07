#[cfg(unix)]
use std::error::Error;
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use yali_core::CancellationToken;

#[cfg(unix)]
use crate::llama_process::LlamaLaunchSpec;
use crate::llama_process::{LlamaServerConfig, LlamaServerManager};
#[cfg(unix)]
use crate::process_tests::{create_dummy_gguf, ensure_mock_launcher};

#[cfg(unix)]
#[tokio::test]
async fn idle_ttl_evicts_idle_server_but_never_evicts_active_stream_lease()
-> Result<(), Box<dyn Error + Send + Sync>> {
    let dir = std::env::temp_dir().join(format!(
        "yali-idle-ttl-test-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir)?;
    let bin = ensure_mock_launcher()?;
    let model = create_dummy_gguf("idle-model.gguf")?;
    let rt_dir = dir.join("runtime");

    let mgr = LlamaServerManager::new(LlamaServerConfig {
        binary_path: bin,
        startup_timeout: Duration::from_secs(10),
        health_poll_interval: Duration::from_millis(25),
        shutdown_timeout: Duration::from_secs(3),
        extra_args: Vec::new(),
    })?
    .with_runtime_dir(rt_dir);
    mgr.set_cpu_threads(Some(4));
    assert!(
        mgr.config_snapshot()
            .extra_args
            .contains(&"--threads".to_owned())
    );

    let spec = LlamaLaunchSpec::new(&model, 2048, None)?;
    let cancel = CancellationToken::new();
    let lease = mgr.acquire_lease(spec, &cancel).await?;
    assert_eq!(mgr.active_lease_count(), 1);
    assert!(mgr.active_pid().await.is_some());

    tokio::time::sleep(Duration::from_millis(130)).await;
    let evicted_while_busy = mgr.evict_if_idle(Duration::from_millis(100)).await?;
    assert!(
        !evicted_while_busy,
        "idle TTL must NEVER evict while an active stream lease is held"
    );
    assert!(mgr.active_pid().await.is_some());

    drop(lease);
    assert_eq!(mgr.active_lease_count(), 0);
    assert!(!mgr.evict_if_idle(Duration::from_millis(100)).await?);

    tokio::time::sleep(Duration::from_millis(130)).await;
    let evicted_after_idle = mgr.evict_if_idle(Duration::from_millis(100)).await?;
    assert!(
        evicted_after_idle,
        "idle server should be evicted once idle duration exceeds TTL"
    );
    assert!(mgr.active_pid().await.is_none());

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn set_cpu_threads_normalizes_zero_to_auto() -> Result<(), Box<dyn std::error::Error>> {
    let mgr = LlamaServerManager::new(LlamaServerConfig::default())?;
    mgr.set_cpu_threads(Some(8));
    assert_eq!(mgr.cpu_threads(), Some(8));
    assert_eq!(
        mgr.config_snapshot().extra_args,
        vec!["--threads".to_owned(), "8".to_owned()]
    );
    mgr.set_cpu_threads(Some(0));
    assert_eq!(mgr.cpu_threads(), None);
    assert!(mgr.config_snapshot().extra_args.is_empty());
    Ok(())
}
