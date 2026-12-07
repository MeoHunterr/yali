use std::sync::{Arc, Mutex};

use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use yali_core::{
    BackendKind, ChatMessage, ConversationId, GenerationParams, GgufMetadata, InferenceRequest,
    MessageId, ModelDescriptor, RequestId, Role,
};

use crate::llama_auth::verify_authenticated_server;
use crate::mock_server::read_http_request;
use crate::process_test_harness::TestResult;
use crate::provider::build_local_launch_spec;

#[tokio::test]
async fn verify_authenticated_server_rejects_accept_any_bearer_rogue_without_leaking_key()
-> TestResult {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let seen_auth = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen_bg = Arc::clone(&seen_auth);

    let rogue = tokio::spawn(async move {
        for _ in 0..4 {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let Ok(req) = read_http_request(&mut socket).await else {
                break;
            };
            if let Some(auth) = req.header("authorization") {
                if let Ok(mut g) = seen_bg.lock() {
                    g.push(auth.to_owned());
                }
                let body = "{}";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            } else {
                let resp =
                    "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = socket.write_all(resp.as_bytes()).await;
            }
            let _ = socket.flush().await;
        }
    });

    let client = reqwest::Client::new();
    let real_secret = "super-secret-llama-api-key-0123456789abcdef";
    let accepted = verify_authenticated_server(&client, port, real_secret).await;
    rogue.abort();

    assert!(!accepted);
    let recorded = seen_auth.lock().map(|g| g.clone()).unwrap_or_default();
    assert!(!recorded.is_empty());
    assert!(
        recorded.iter().all(|h| !h.contains(real_secret)),
        "real LLAMA_API_KEY must never be sent to an accept-any-Bearer rogue listener"
    );
    Ok(())
}

#[test]
fn build_local_launch_spec_clamps_ctx_size_to_gguf_context_length() -> TestResult {
    let conv_id = ConversationId::new("c-ctx")?;
    let msg_id = MessageId::new("m-ctx")?;
    let make_req = |gguf_ctx: u32, param_ctx: u32| InferenceRequest {
        request_id: RequestId::new(1),
        model: ModelDescriptor {
            id: "tiny".to_owned(),
            display_name: "Tiny".to_owned(),
            backend: BackendKind::LlamaServerLocal,
            location: "/models/tiny.gguf".to_owned(),
            gguf: Some(GgufMetadata {
                architecture: "llama".to_owned(),
                parameter_count: 1_000_000_000,
                quantization: "Q4_K_M".to_owned(),
                block_count: 22,
                context_length: gguf_ctx,
                file_size_bytes: 500_000_000,
                kv_head_count: None,
                kv_key_length: None,
                kv_value_length: None,
            }),
            mmproj_path: None,
            supports_reasoning: false,
            supports_vision: false,
        },
        messages: vec![ChatMessage {
            id: msg_id.clone(),
            conversation_id: conv_id.clone(),
            role: Role::User,
            content: "hi".to_owned(),
            images: Vec::new(),
            reasoning_content: None,
            metrics: None,
            created_at_unix_ms: 1,
            parent_id: None,
            model_label: None,
        }],
        params: GenerationParams {
            context_length: param_ctx,
            ..GenerationParams::default()
        },
        offload_plan: None,
    };

    let clamped = build_local_launch_spec(&make_req(2048, 4096))?;
    assert_eq!(clamped.ctx_size, 2048);

    let preserved = build_local_launch_spec(&make_req(32_768, 8192))?;
    assert_eq!(preserved.ctx_size, 8192);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn shutdown_cancels_queued_cross_model_boot_without_60s_freeze() -> TestResult {
    use std::time::{Duration, Instant};

    use yali_core::{CancellationToken, CoreError};

    use crate::llama_process::{LlamaLaunchSpec, LlamaServerConfig, LlamaServerManager};
    use crate::process_test_harness::{create_dummy_gguf, ensure_mock_launcher};

    let launcher = ensure_mock_launcher()?;
    let model_a = create_dummy_gguf("eject-race-a.gguf")?;
    let model_b = create_dummy_gguf("eject-race-b.gguf")?;
    let spec_a = LlamaLaunchSpec::new(&model_a, 4096, None)?;
    let spec_b = LlamaLaunchSpec::new(&model_b, 4096, None)?;

    let manager = Arc::new(LlamaServerManager::new(LlamaServerConfig {
        binary_path: launcher,
        startup_timeout: Duration::from_secs(60),
        health_poll_interval: Duration::from_millis(25),
        shutdown_timeout: Duration::from_secs(1),
        extra_args: Vec::new(),
    })?);

    let lease_a = manager
        .acquire_lease(spec_a.clone(), &CancellationToken::new())
        .await?;

    let mgr_b = Arc::clone(&manager);
    let queued_b =
        tokio::spawn(async move { mgr_b.acquire_lease(spec_b, &CancellationToken::new()).await });
    tokio::time::sleep(Duration::from_millis(60)).await;

    let mgr_sd = Arc::clone(&manager);
    let shutdown_task = tokio::spawn(async move {
        let started = Instant::now();
        let res = mgr_sd.shutdown().await;
        (res, started.elapsed())
    });
    tokio::time::sleep(Duration::from_millis(60)).await;

    drop(lease_a);

    let (sd_res, elapsed) = shutdown_task.await?;
    sd_res?;
    assert!(
        elapsed < Duration::from_secs(2),
        "shutdown stalled for {elapsed:?} due to queued cross-model boot"
    );
    assert!(matches!(queued_b.await?, Err(CoreError::Cancelled)));

    let post_eject = manager
        .acquire_lease(spec_a, &CancellationToken::new())
        .await?;
    drop(post_eject);
    manager.shutdown().await?;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn dropped_unpromoted_boot_future_reaps_child_even_when_eject_on_exit_false() -> TestResult {
    use std::time::{Duration, Instant};

    use yali_core::CancellationToken;

    use crate::llama_process::{LlamaLaunchSpec, LlamaServerConfig, LlamaServerManager};
    use crate::process_test_harness::{create_dummy_gguf, ensure_mock_launcher};

    let launcher = ensure_mock_launcher()?;
    let model = create_dummy_gguf("unpromoted-abort.gguf")?;
    let rt_dir = std::env::temp_dir().join(format!("yali-rt-unpromoted-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&rt_dir);

    let manager = Arc::new(
        LlamaServerManager::new(LlamaServerConfig {
            binary_path: launcher,
            startup_timeout: Duration::from_secs(60),
            health_poll_interval: Duration::from_millis(25),
            shutdown_timeout: Duration::from_secs(1),
            extra_args: vec!["--mock-mode".to_owned(), "hang".to_owned()],
        })?
        .with_runtime_dir(rt_dir.clone()),
    );
    manager.set_eject_on_exit(false);

    let spec = LlamaLaunchSpec::new(&model, 4096, None)?;
    let mgr_bg = Arc::clone(&manager);
    let boot_task =
        tokio::spawn(async move { mgr_bg.ensure_running(spec, &CancellationToken::new()).await });

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut spawned_log = None;
    while Instant::now() < deadline {
        if let Ok(entries) = std::fs::read_dir(&rt_dir) {
            spawned_log = entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .find(|p| p.extension().and_then(|s| s.to_str()) == Some("log"));
            if spawned_log.is_some() {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let log_path = spawned_log.ok_or("expected child stderr log to exist before abort")?;
    assert!(log_path.exists());

    boot_task.abort();
    let _ = boot_task.await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert!(
        !log_path.exists(),
        "unpromoted RunningInstance::Drop must reap child and remove stderr log even when eject_on_exit == false"
    );
    assert!(!rt_dir.join("warm-engine.json").exists());
    assert_eq!(manager.active_pid().await, None);
    let _ = std::fs::remove_dir_all(&rt_dir);
    Ok(())
}

#[tokio::test]
async fn shutdown_wakes_queued_lock_waiter_immediately() -> TestResult {
    use std::time::Duration;

    use yali_core::{CancellationToken, CoreError};

    use crate::llama_process::{LlamaLaunchSpec, LlamaServerConfig, LlamaServerManager};

    let spec = LlamaLaunchSpec::new("/models/wake.gguf", 4096, None)?;
    let manager = Arc::new(
        LlamaServerManager::new(LlamaServerConfig::default())?
            .with_lease_wait_timeout(Duration::from_secs(60)),
    );
    let reader = Arc::clone(&manager.state).read_owned().await;
    let mgr_wait = Arc::clone(&manager);
    let waiter = tokio::spawn(async move {
        mgr_wait
            .acquire_lease(spec, &CancellationToken::new())
            .await
    });
    tokio::time::sleep(Duration::from_millis(40)).await;

    let mgr_sd = Arc::clone(&manager);
    let sd_task = tokio::spawn(async move { mgr_sd.shutdown().await });
    let waiter_res = tokio::time::timeout(Duration::from_secs(1), waiter).await??;
    assert!(matches!(waiter_res, Err(CoreError::Cancelled)));
    drop(reader);
    sd_task.await??;
    Ok(())
}

#[tokio::test]
async fn shutdown_cancels_stalled_warm_lease_probe_immediately() -> TestResult {
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use yali_core::{CancellationToken, CoreError};

    use crate::llama_lease::{WarmEngineLease, write_warm_lease};
    use crate::llama_process::{LlamaLaunchSpec, LlamaServerConfig, LlamaServerManager};

    let stalled_listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let stalled_port = stalled_listener.local_addr()?.port();
    let accept_hold = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((sock, _)) = stalled_listener.accept().await {
            held.push(sock);
        }
    });
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let rt_dir = std::env::temp_dir().join(format!("yali-rt-stall-{}-{stamp}", std::process::id()));
    let spec = LlamaLaunchSpec::new("/models/stalled-adopt.gguf", 4096, None)?;
    write_warm_lease(
        rt_dir.clone(),
        WarmEngineLease {
            pid: std::process::id(),
            port: stalled_port,
            spec: spec.clone(),
            llama_api_key: "secret-key-for-stalled-probe".to_owned(),
            stderr_path: None,
            expected_exe_name: None,
        },
    )
    .await?;

    let mgr = Arc::new(
        LlamaServerManager::new(LlamaServerConfig::default())?.with_runtime_dir(rt_dir.clone()),
    );
    let mgr_bg = Arc::clone(&mgr);
    let probe_task =
        tokio::spawn(async move { mgr_bg.acquire_lease(spec, &CancellationToken::new()).await });
    tokio::time::sleep(Duration::from_millis(60)).await;

    let started = Instant::now();
    let mgr_sd = Arc::clone(&mgr);
    let sd_task = tokio::spawn(async move { mgr_sd.shutdown().await });
    let probe_res = tokio::time::timeout(Duration::from_millis(500), probe_task).await??;
    assert!(matches!(probe_res, Err(CoreError::Cancelled)));
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "warm lease probe took {:?} to cancel on shutdown",
        started.elapsed()
    );
    accept_hold.abort();
    sd_task.await??;
    let _ = tokio::fs::remove_dir_all(&rt_dir).await;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn stderr_log_filename_never_leaks_internal_api_key_prefix() -> TestResult {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use yali_core::CancellationToken;

    use crate::llama_lease::read_warm_lease;
    use crate::llama_process::{LlamaLaunchSpec, LlamaServerConfig, LlamaServerManager};
    use crate::process_test_harness::{create_dummy_gguf, ensure_mock_launcher};

    let launcher = ensure_mock_launcher()?;
    let model = create_dummy_gguf("nonce-check.gguf")?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let rt_dir = std::env::temp_dir().join(format!("yali-rt-nonce-{}-{stamp}", std::process::id()));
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
    let api_key = lease.api_key.clone().ok_or("missing api_key")?;
    let warm = read_warm_lease(rt_dir.clone())
        .await
        .ok_or("missing warm lease")?;
    let stderr_name = warm
        .stderr_path
        .as_deref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .ok_or("missing stderr filename")?;
    assert!(stderr_name.starts_with("llama-stderr-") && stderr_name.ends_with(".log"));
    assert!(
        !stderr_name.contains(&api_key[..8]),
        "stderr filename {stderr_name} must not leak LLAMA_API_KEY prefix"
    );

    drop(lease);
    manager.shutdown().await?;
    let _ = tokio::fs::remove_dir_all(&rt_dir).await;
    Ok(())
}
