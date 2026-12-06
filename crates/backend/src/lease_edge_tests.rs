use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::{Notify, mpsc};
use yali_core::{ApiServerConfig, BackendKind, CancellationToken, CoreError, ModelDescriptor};

use crate::api_server::LocalApiServer;
use crate::llama_lease::{
    WarmEngineLease, read_warm_lease, remove_stale_stderr, resolve_runtime_dir_with,
    write_warm_lease,
};
use crate::llama_process::{
    BUSY_LEASE_ERR_PREFIX, LlamaLaunchSpec, LlamaServerConfig, LlamaServerManager,
};
use crate::mock_server::MockModelStorage;
use crate::process_test_harness::TestResult;

#[tokio::test]
async fn acquire_lease_times_out_on_read_owned_contention_with_503_busy_error() -> TestResult {
    let spec = LlamaLaunchSpec::new("/models/contended.gguf", 4096, None)?;
    let manager = Arc::new(
        LlamaServerManager::new(LlamaServerConfig::default())?
            .with_lease_wait_timeout(Duration::from_millis(120)),
    );
    let write_guard = Arc::clone(&manager.state).write_owned().await;

    let started = Instant::now();
    let err = manager.acquire_lease(spec, &CancellationToken::new()).await;
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(matches!(
        &err,
        Err(CoreError::Backend { kind: BackendKind::LlamaServerLocal, message })
            if message.starts_with(BUSY_LEASE_ERR_PREFIX)
    ));

    let models = vec![ModelDescriptor {
        id: "contended".to_owned(),
        display_name: "Contended".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: "/models/contended.gguf".to_owned(),
        gguf: None,
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: false,
    }];
    let (log_tx, _log_rx) = mpsc::channel(8);
    let srv = LocalApiServer::start(
        ApiServerConfig {
            port: 0,
            enable_cors: false,
            api_key: None,
        },
        MockModelStorage::with_models(models),
        Arc::clone(&manager),
        Arc::new(RwLock::new(HashMap::new())),
        log_tx,
    )
    .await?;

    let resp = reqwest::Client::new()
        .post(format!(
            "http://127.0.0.1:{}/v1/chat/completions",
            srv.port()
        ))
        .json(&serde_json::json!({
            "model": "contended",
            "messages": [{"role": "user", "content": "hi"}],
            "stream": false
        }))
        .send()
        .await?;
    assert_eq!(resp.status().as_u16(), 503);
    assert!(resp.text().await?.contains(BUSY_LEASE_ERR_PREFIX));

    drop(write_guard);
    srv.stop().await;
    Ok(())
}

#[tokio::test]
async fn acquire_lease_enforces_single_shared_wait_deadline_across_stages() -> TestResult {
    let spec = LlamaLaunchSpec::new("/models/shared-deadline.gguf", 4096, None)?;
    let manager = Arc::new(
        LlamaServerManager::new(LlamaServerConfig::default())?
            .with_lease_wait_timeout(Duration::from_millis(300)),
    );
    let locks_ready = Arc::new(Notify::new());
    let ready_bg = Arc::clone(&locks_ready);
    let mgr_bg = Arc::clone(&manager);

    let holder = tokio::spawn(async move {
        let gate = mgr_bg.boot_gate.lock().await;
        let write_guard = Arc::clone(&mgr_bg.state).write_owned().await;
        ready_bg.notify_one();
        tokio::time::sleep(Duration::from_millis(180)).await;
        let _read_guard = write_guard.downgrade();
        drop(gate);
        tokio::time::sleep(Duration::from_secs(1)).await;
    });

    locks_ready.notified().await;
    let started = Instant::now();
    let res = manager.acquire_lease(spec, &CancellationToken::new()).await;
    let elapsed = started.elapsed();
    holder.abort();
    let _ = holder.await;

    assert!(matches!(
        &res,
        Err(CoreError::Backend { kind: BackendKind::LlamaServerLocal, message })
            if message.starts_with(BUSY_LEASE_ERR_PREFIX)
    ));
    assert!(
        elapsed < Duration::from_millis(440),
        "acquire_lease waited {elapsed:?}, exceeding single shared 300ms deadline across stages"
    );
    Ok(())
}

#[tokio::test]
async fn expired_deadline_fails_busy_even_when_uncontended_locks_are_ready() -> TestResult {
    let manager = LlamaServerManager::new(LlamaServerConfig::default())?
        .with_lease_wait_timeout(Duration::from_millis(100));
    let cancel = CancellationToken::new();
    let expired = tokio::time::Instant::now()
        .checked_sub(Duration::from_millis(1))
        .unwrap_or_else(tokio::time::Instant::now);

    let gate_res = manager.lock_boot_gate(&cancel, expired, 0).await;
    assert!(matches!(
        gate_res,
        Err(CoreError::Backend { kind: BackendKind::LlamaServerLocal, message })
            if message.starts_with(BUSY_LEASE_ERR_PREFIX)
    ));

    let write_res = manager.lock_state_write(&cancel, expired, 0).await;
    assert!(matches!(
        write_res,
        Err(CoreError::Backend { kind: BackendKind::LlamaServerLocal, message })
            if message.starts_with(BUSY_LEASE_ERR_PREFIX)
    ));
    Ok(())
}

#[tokio::test]
async fn remove_stale_stderr_only_unlinks_validated_llama_stderr_logs() -> TestResult {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("yali-stderr-val-{}-{stamp}", std::process::id()));
    let rt_dir = root.join("runtime");
    let other_dir = root.join("other");
    tokio::fs::create_dir_all(&rt_dir).await?;
    tokio::fs::create_dir_all(&other_dir).await?;

    let valid_log = rt_dir.join("llama-stderr-1234-8080-deadbeef.log");
    let lease_file = rt_dir.join("warm-engine.json");
    let empty_mid = rt_dir.join("llama-stderr-.log");
    let wrong_name = rt_dir.join("other.log");
    let outside_log = other_dir.join("llama-stderr-9999-8080-abcd1234.log");
    for path in [
        &valid_log,
        &lease_file,
        &empty_mid,
        &wrong_name,
        &outside_log,
    ] {
        tokio::fs::write(path, b"data").await?;
    }

    remove_stale_stderr(&rt_dir, Some(&valid_log)).await;
    assert!(!valid_log.exists());

    for keep in [&lease_file, &empty_mid, &wrong_name, &outside_log] {
        remove_stale_stderr(&rt_dir, Some(keep)).await;
        assert!(keep.exists(), "must not unlink {}", keep.display());
    }

    #[cfg(unix)]
    {
        let target = other_dir.join("keep-target.txt");
        tokio::fs::write(&target, b"keep").await?;
        let sym_log = rt_dir.join("llama-stderr-1-8080-sym00001.log");
        std::os::unix::fs::symlink(&target, &sym_log)?;
        remove_stale_stderr(&rt_dir, Some(&sym_log)).await;
        assert!(target.exists());
        assert!(tokio::fs::symlink_metadata(&sym_log).await.is_ok());
    }

    let _ = tokio::fs::remove_dir_all(&root).await;
    Ok(())
}

#[tokio::test]
async fn read_warm_lease_sanitizes_tampered_stderr_path() -> TestResult {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let rt_dir =
        std::env::temp_dir().join(format!("yali-lease-san-{}-{stamp}", std::process::id()));
    let spec = LlamaLaunchSpec::new("/models/m.gguf", 4096, None)?;

    let bad_lease = WarmEngineLease {
        pid: 42,
        port: 8080,
        spec: spec.clone(),
        llama_api_key: "secret-key".to_owned(),
        stderr_path: Some(rt_dir.join("warm-engine.json")),
        expected_exe_name: Some("llama-server".to_owned()),
    };
    write_warm_lease(rt_dir.clone(), bad_lease).await?;
    let loaded_bad = read_warm_lease(rt_dir.clone())
        .await
        .ok_or("missing lease")?;
    assert_eq!(loaded_bad.stderr_path, None);

    let good_stderr = rt_dir.join("llama-stderr-42-8080-0123abcd.log");
    let good_lease = WarmEngineLease {
        pid: 42,
        port: 8080,
        spec,
        llama_api_key: "secret-key".to_owned(),
        stderr_path: Some(good_stderr.clone()),
        expected_exe_name: Some("llama-server".to_owned()),
    };
    write_warm_lease(rt_dir.clone(), good_lease).await?;
    let loaded_good = read_warm_lease(rt_dir.clone())
        .await
        .ok_or("missing lease")?;
    assert_eq!(loaded_good.stderr_path, Some(good_stderr));

    let _ = tokio::fs::remove_dir_all(&rt_dir).await;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn runtime_dir_rejects_symlink_yali_parent_and_symlink_dir_on_write_read_unlink() -> TestResult
{
    use std::os::unix::fs::{PermissionsExt, symlink};

    use crate::llama_lease::remove_warm_lease;

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("yali-rt-sym-{}-{stamp}", std::process::id()));
    let victim = root.join("victim");
    tokio::fs::create_dir_all(&victim).await?;
    std::fs::set_permissions(&victim, std::fs::Permissions::from_mode(0o755))?;
    let victim_log = victim.join("llama-stderr-9-8080-keep0001.log");
    let victim_lease = victim.join("warm-engine.json");
    tokio::fs::write(&victim_log, b"keep-log").await?;
    tokio::fs::write(&victim_lease, b"keep-lease").await?;

    let spec = LlamaLaunchSpec::new("/models/m.gguf", 4096, None)?;
    let lease = WarmEngineLease {
        pid: 42,
        port: 8080,
        spec,
        llama_api_key: "secret-key".to_owned(),
        stderr_path: None,
        expected_exe_name: Some("llama-server".to_owned()),
    };

    let sym_yali = root.join("wrap").join("yali");
    tokio::fs::create_dir_all(root.join("wrap")).await?;
    symlink(&victim, &sym_yali)?;
    assert!(
        write_warm_lease(sym_yali.join("runtime"), lease)
            .await
            .is_err()
    );
    assert!(!victim.join("runtime").exists());
    assert_eq!(
        std::fs::metadata(&victim)?.permissions().mode() & 0o777,
        0o755
    );

    let sym_rt = root.join("sym-runtime");
    symlink(&victim, &sym_rt)?;
    assert!(read_warm_lease(sym_rt.clone()).await.is_none());
    remove_stale_stderr(
        &sym_rt,
        Some(&sym_rt.join("llama-stderr-9-8080-keep0001.log")),
    )
    .await;
    remove_warm_lease(&sym_rt).await;
    assert!(victim_log.exists());
    assert!(victim_lease.exists());

    let _ = tokio::fs::remove_dir_all(&root).await;
    Ok(())
}

#[test]
fn resolve_runtime_dir_supports_windows_localappdata_and_userprofile_fallback() {
    let win_local = resolve_runtime_dir_with(true, false, |k| match k {
        "LOCALAPPDATA" => Some("C:\\Users\\alice\\AppData\\Local".to_owned()),
        "USERPROFILE" => Some("C:\\Users\\alice".to_owned()),
        "HOME" => Some("/c/Users/alice".to_owned()),
        _ => None,
    });
    assert_eq!(
        win_local,
        PathBuf::from("C:\\Users\\alice\\AppData\\Local")
            .join("yali")
            .join("runtime")
    );

    let win_profile = resolve_runtime_dir_with(true, false, |k| match k {
        "LOCALAPPDATA" => Some("  ".to_owned()),
        "USERPROFILE" => Some("C:\\Users\\alice".to_owned()),
        "HOME" => Some("/c/Users/alice".to_owned()),
        _ => None,
    });
    assert_eq!(
        win_profile,
        PathBuf::from("C:\\Users\\alice")
            .join("AppData")
            .join("Local")
            .join("yali")
            .join("runtime")
    );

    let mac_rt = resolve_runtime_dir_with(false, true, |k| match k {
        "HOME" => Some("/Users/alice".to_owned()),
        _ => None,
    });
    assert_eq!(
        mac_rt,
        PathBuf::from("/Users/alice")
            .join("Library")
            .join("Application Support")
            .join("yali")
            .join("runtime")
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn pid_reuse_guard_rejects_mismatched_exe_and_never_signals_unrelated_pid() -> TestResult {
    use crate::llama_pid::{is_pid_alive_owned, read_pid_exe_name, terminate_pid};

    let self_pid = std::process::id();
    let actual_exe = read_pid_exe_name(self_pid).ok_or("expected /proc cmdline exe name")?;
    assert!(is_pid_alive_owned(self_pid, Some(&actual_exe)));
    assert!(!is_pid_alive_owned(
        self_pid,
        Some("definitely-not-this-binary")
    ));
    terminate_pid(
        self_pid,
        Some("definitely-not-this-binary"),
        Duration::from_millis(50),
    )
    .await;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn sync_eject_on_exit_updates_warm_lease_file_for_running_engine() -> TestResult {
    use crate::llama_process::{LlamaServerConfig, LlamaServerManager};
    use crate::process_test_harness::{create_dummy_gguf, ensure_mock_launcher};

    let launcher = ensure_mock_launcher()?;
    let model = create_dummy_gguf("sync-eject.gguf")?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let rt_dir = std::env::temp_dir().join(format!("yali-sync-ej-{}-{stamp}", std::process::id()));
    let mgr = LlamaServerManager::new(LlamaServerConfig {
        binary_path: launcher,
        startup_timeout: Duration::from_secs(5),
        health_poll_interval: Duration::from_millis(25),
        shutdown_timeout: Duration::from_secs(2),
        extra_args: Vec::new(),
    })?
    .with_runtime_dir(rt_dir.clone());

    let spec = LlamaLaunchSpec::new(&model, 4096, None)?;
    let _url = mgr
        .ensure_running(spec, &yali_core::CancellationToken::new())
        .await?;
    assert!(rt_dir.join("warm-engine.json").exists());
    assert!(mgr.sync_eject_on_exit(true).await);
    assert!(!rt_dir.join("warm-engine.json").exists());
    assert!(mgr.sync_eject_on_exit(false).await);
    let lease = read_warm_lease(rt_dir.clone())
        .await
        .ok_or("expected re-persisted lease")?;
    assert!(lease.expected_exe_name.is_some());

    mgr.shutdown().await?;
    let _ = tokio::fs::remove_dir_all(&rt_dir).await;
    Ok(())
}
