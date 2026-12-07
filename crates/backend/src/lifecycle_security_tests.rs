#![allow(clippy::too_many_lines)]

use yali_core::{BackendKind, CoreError};

use crate::endpoint_guard::{ensure_bearer_transport_safe, resolve_endpoint};
use crate::http_client::{EndpointConfig, HttpStreamClient};
use crate::llama_auth::read_stderr_tail;
use crate::llama_lease::WarmEngineLease;
use crate::llama_process::{LlamaLaunchSpec, UpstreamLease};
use crate::process_test_harness::TestResult;

#[test]
fn origin_scoped_credentials_plaintext_http_guard_and_debug_redaction() -> TestResult {
    let fallback = EndpointConfig::new("https://api.openai.com/v1").with_api_key("sk-secret-999");

    let same_origin = resolve_endpoint("https://api.openai.com:443/v1/chat", &fallback);
    assert_eq!(same_origin.api_key.as_deref(), Some("sk-secret-999"));

    let diff_host = resolve_endpoint("https://evil.example/v1", &fallback);
    assert_eq!(diff_host.api_key, None);

    let diff_port = resolve_endpoint("https://api.openai.com:8443/v1", &fallback);
    assert_eq!(diff_port.api_key, None);

    let diff_scheme = resolve_endpoint("http://api.openai.com/v1", &fallback);
    assert_eq!(diff_scheme.api_key, None);

    assert!(ensure_bearer_transport_safe("https://api.openai.com/v1", Some("sk-1")).is_ok());
    assert!(ensure_bearer_transport_safe("http://127.0.0.1:11434/v1", Some("sk-1")).is_ok());
    assert!(ensure_bearer_transport_safe("http://localhost:8080/v1", Some("sk-1")).is_ok());
    assert!(ensure_bearer_transport_safe("http://[::1]:8080/v1", Some("sk-1")).is_ok());
    assert!(ensure_bearer_transport_safe("http://192.168.1.50:8080/v1", None).is_ok());
    assert!(matches!(
        ensure_bearer_transport_safe("http://api.example.com/v1", Some("sk-1")),
        Err(CoreError::Validation(_))
    ));

    let ep_dbg = format!("{fallback:?}");
    assert!(!ep_dbg.contains("sk-secret-999"));
    assert!(ep_dbg.contains("<redacted>"));

    let lease_dbg = format!(
        "{:?}",
        WarmEngineLease {
            pid: 42,
            port: 9999,
            spec: LlamaLaunchSpec::new("/tmp/m.gguf", 4096, None)?,
            llama_api_key: "internal-secret-abc".to_owned(),
            stderr_path: None,
            expected_exe_name: Some("llama-server".to_owned()),
        }
    );
    assert!(!lease_dbg.contains("internal-secret-abc"));
    assert!(lease_dbg.contains("<redacted>"));

    let mut up = UpstreamLease::unmanaged("http://127.0.0.1:9".to_owned());
    up.api_key = Some("lease-secret-xyz".to_owned());
    assert!(!format!("{up:?}").contains("lease-secret-xyz"));
    Ok(())
}

#[tokio::test]
async fn http_client_refuses_bearer_token_over_plaintext_non_loopback() -> TestResult {
    let client = HttpStreamClient::new()?;
    let insecure = EndpointConfig::new("http://api.example.com/v1").with_api_key("sk-plaintext");
    assert!(matches!(
        client
            .check_health(BackendKind::OpenAiCompatible, &insecure)
            .await,
        Err(CoreError::Validation(_))
    ));
    assert!(matches!(
        client
            .list_models(BackendKind::OpenAiCompatible, &insecure)
            .await,
        Err(CoreError::Validation(_))
    ));
    Ok(())
}

#[tokio::test]
async fn stderr_tail_reads_only_last_8kib_via_seek() -> TestResult {
    let path = std::env::temp_dir().join(format!("yali-tail-test-{}.log", std::process::id()));
    let mut big = vec![b'A'; 40_000];
    big.extend_from_slice(b"TAIL_SENTINEL_OK\n");
    tokio::fs::write(&path, &big).await?;

    let tail = read_stderr_tail(&path).await;
    let _ = tokio::fs::remove_file(&path).await;
    assert!(tail.ends_with("TAIL_SENTINEL_OK"));
    assert!(tail.len() <= 8 * 1024);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn llama_child_enforces_env_api_key_not_cli_and_rejects_unauthenticated_calls() -> TestResult
{
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    use yali_core::CancellationToken;

    use crate::llama_process::{LlamaServerConfig, LlamaServerManager};
    use crate::process_test_harness::{create_dummy_gguf, ensure_mock_launcher};

    let launcher = ensure_mock_launcher()?;
    let model = create_dummy_gguf("auth-check.gguf")?;
    let rt_dir = std::env::temp_dir().join(format!("yali-rt-auth-{}-{}", std::process::id(), 1));
    let _ = std::fs::remove_dir_all(&rt_dir);

    let manager = LlamaServerManager::new(LlamaServerConfig {
        binary_path: launcher,
        startup_timeout: Duration::from_secs(5),
        health_poll_interval: Duration::from_millis(25),
        shutdown_timeout: Duration::from_secs(2),
        extra_args: Vec::new(),
    })?
    .with_runtime_dir(rt_dir.clone());

    let spec = LlamaLaunchSpec::new(&model, 4096, None)?;
    let lease = manager
        .acquire_lease(spec, &CancellationToken::new())
        .await?;
    let api_key = lease.api_key.clone().ok_or("expected managed api_key")?;
    assert_eq!(api_key.len(), 64);

    let dir_mode = std::fs::metadata(&rt_dir)?.permissions().mode() & 0o777;
    assert_eq!(dir_mode, 0o700);
    let lease_file = rt_dir.join("warm-engine.json");
    let lease_mode = std::fs::metadata(&lease_file)?.permissions().mode() & 0o777;
    assert_eq!(lease_mode, 0o600);

    let client = reqwest::Client::new();
    let unauth_props = client
        .get(format!("{}/props", lease.base_url))
        .send()
        .await?;
    assert_eq!(unauth_props.status().as_u16(), 401);

    let authed_props = client
        .get(format!("{}/props", lease.base_url))
        .bearer_auth(&api_key)
        .send()
        .await?;
    assert_eq!(authed_props.status().as_u16(), 200);
    let body: serde_json::Value = authed_props.json().await?;
    assert_eq!(body["cli_key"], false);

    drop(lease);
    manager.shutdown().await?;
    assert!(!lease_file.exists());
    let _ = std::fs::remove_dir_all(&rt_dir);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn shutdown_cancels_stalled_boot_immediately_instead_of_blocking_60s() -> TestResult {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use yali_core::CancellationToken;

    use crate::llama_process::{LlamaServerConfig, LlamaServerManager};
    use crate::process_test_harness::{create_dummy_gguf, ensure_mock_launcher};

    let launcher = ensure_mock_launcher()?;
    let model = create_dummy_gguf("hang-eject.gguf")?;
    let spec = LlamaLaunchSpec::new(&model, 4096, None)?;
    let manager = Arc::new(LlamaServerManager::new(LlamaServerConfig {
        binary_path: launcher,
        startup_timeout: Duration::from_secs(60),
        health_poll_interval: Duration::from_millis(25),
        shutdown_timeout: Duration::from_secs(1),
        extra_args: vec!["--mock-mode".to_owned(), "hang".to_owned()],
    })?);

    let mgr_bg = Arc::clone(&manager);
    let boot_task =
        tokio::spawn(async move { mgr_bg.ensure_running(spec, &CancellationToken::new()).await });
    tokio::time::sleep(Duration::from_millis(120)).await;

    let started = Instant::now();
    manager.shutdown().await?;
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(matches!(boot_task.await?, Err(CoreError::Cancelled)));
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn warm_engine_adopts_existing_pid_and_replaces_cleanly_on_model_switch() -> TestResult {
    use std::time::Duration;

    use yali_core::CancellationToken;

    use crate::llama_process::{LlamaServerConfig, LlamaServerManager};
    use crate::process_test_harness::{create_dummy_gguf, ensure_mock_launcher};

    let launcher = ensure_mock_launcher()?;
    let model_a = create_dummy_gguf("warm-adopt-a.gguf")?;
    let model_b = create_dummy_gguf("warm-adopt-b.gguf")?;
    let rt_dir = std::env::temp_dir().join(format!("yali-rt-adopt-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&rt_dir);

    let spec_a = LlamaLaunchSpec::new(&model_a, 4096, None)?;
    let spec_b = LlamaLaunchSpec::new(&model_b, 4096, None)?;

    let (pid1, url1) = {
        let mgr1 = LlamaServerManager::new(LlamaServerConfig {
            binary_path: launcher.clone(),
            startup_timeout: Duration::from_secs(5),
            health_poll_interval: Duration::from_millis(25),
            shutdown_timeout: Duration::from_secs(1),
            extra_args: Vec::new(),
        })?
        .with_runtime_dir(rt_dir.clone());
        mgr1.set_eject_on_exit(false);
        let url = mgr1
            .ensure_running(spec_a.clone(), &CancellationToken::new())
            .await?;
        let pid = mgr1.active_pid().await.ok_or("missing pid1")?;
        (pid, url)
    };

    let mgr2 = LlamaServerManager::new(LlamaServerConfig {
        binary_path: launcher,
        startup_timeout: Duration::from_secs(5),
        health_poll_interval: Duration::from_millis(25),
        shutdown_timeout: Duration::from_secs(2),
        extra_args: Vec::new(),
    })?
    .with_runtime_dir(rt_dir.clone());
    mgr2.set_eject_on_exit(false);

    let url2 = mgr2
        .ensure_running(spec_a, &CancellationToken::new())
        .await?;
    let pid2 = mgr2.active_pid().await.ok_or("missing adopted pid")?;
    assert_eq!(pid2, pid1);
    assert_eq!(url2, url1);

    let url_b = mgr2
        .ensure_running(spec_b, &CancellationToken::new())
        .await?;
    let pid_b = mgr2.active_pid().await.ok_or("missing switched pid")?;
    assert_ne!(pid_b, pid1);
    assert_ne!(url_b, url1);
    assert!(reqwest::get(format!("{url1}/health")).await.is_err());

    mgr2.shutdown().await?;
    let _ = std::fs::remove_dir_all(&rt_dir);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn concurrent_cross_model_api_requests_queue_cleanly_without_502() -> TestResult {
    use std::collections::HashMap;
    use std::sync::{Arc, RwLock};
    use std::time::Duration;

    use tokio::sync::mpsc;
    use yali_core::{ApiServerConfig, ModelDescriptor};

    use crate::api_server::LocalApiServer;
    use crate::llama_process::{LlamaServerConfig, LlamaServerManager};
    use crate::mock_server::MockModelStorage;
    use crate::process_test_harness::{create_dummy_gguf, ensure_mock_launcher};

    let launcher = ensure_mock_launcher()?;
    let model_a = create_dummy_gguf("conc-alpha.gguf")?;
    let model_b = create_dummy_gguf("conc-beta.gguf")?;
    let models = vec![
        ModelDescriptor {
            id: "conc-alpha".to_owned(),
            display_name: "conc-alpha".to_owned(),
            backend: BackendKind::LlamaServerLocal,
            location: model_a.display().to_string(),
            gguf: None,
            mmproj_path: None,
            supports_reasoning: false,
            supports_vision: false,
        },
        ModelDescriptor {
            id: "conc-beta".to_owned(),
            display_name: "conc-beta".to_owned(),
            backend: BackendKind::LlamaServerLocal,
            location: model_b.display().to_string(),
            gguf: None,
            mmproj_path: None,
            supports_reasoning: false,
            supports_vision: false,
        },
    ];

    let llama = Arc::new(LlamaServerManager::new(LlamaServerConfig {
        binary_path: launcher,
        startup_timeout: Duration::from_secs(5),
        health_poll_interval: Duration::from_millis(20),
        shutdown_timeout: Duration::from_secs(2),
        extra_args: vec!["--mock-delay-ms".to_owned(), "200".to_owned()],
    })?);
    let (log_tx, _log_rx) = mpsc::channel(32);
    let srv = LocalApiServer::start(
        ApiServerConfig {
            port: 0,
            enable_cors: false,
            api_key: None,
        },
        MockModelStorage::with_models(models),
        Arc::clone(&llama),
        Arc::new(RwLock::new(HashMap::new())),
        log_tx,
    )
    .await?;

    let url = format!("http://127.0.0.1:{}/v1/chat/completions", srv.port());
    let client = reqwest::Client::new();
    let fire = |model: &'static str| {
        let client = client.clone();
        let url = url.clone();
        tokio::spawn(async move {
            let resp = client
                .post(&url)
                .json(&serde_json::json!({
                    "model": model,
                    "messages": [{"role": "user", "content": "hi"}],
                    "stream": false
                }))
                .send()
                .await?;
            let status = resp.status().as_u16();
            let text = resp.text().await?;
            Ok::<(u16, String), reqwest::Error>((status, text))
        })
    };

    let (r1, r2, r3) = tokio::join!(fire("conc-alpha"), fire("conc-alpha"), fire("conc-beta"));
    let (s1, b1) = r1??;
    let (s2, b2) = r2??;
    let (s3, b3) = r3??;
    assert_eq!((s1, s2, s3), (200, 200, 200));
    assert!(b1.contains("model=conc-alpha"));
    assert!(b2.contains("model=conc-alpha"));
    assert!(b3.contains("model=conc-beta"));

    srv.stop().await;
    llama.shutdown().await?;
    Ok(())
}
