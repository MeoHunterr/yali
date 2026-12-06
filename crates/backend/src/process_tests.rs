#[cfg(unix)]
use std::path::Path;
use std::time::Duration;

#[cfg(unix)]
use yali_core::CoreError;
use yali_core::{BackendKind, InferenceProvider};
#[cfg(unix)]
use yali_core::{CancellationToken, OffloadPlan};

use crate::http_client::EndpointConfig;
#[cfg(unix)]
use crate::llama_process::{LlamaLaunchSpec, LlamaServerConfig, LlamaServerManager};
use crate::mock_server::{MockHttpServer, MockReply};
use crate::process_test_harness::{TestResult, stream_first_token};
#[cfg(unix)]
pub(crate) use crate::process_test_harness::{create_dummy_gguf, ensure_mock_launcher};
use crate::provider::{BackendConfig, UnifiedInferenceProvider};

#[cfg(unix)]
#[tokio::test]
async fn captures_stderr_on_early_exit_and_startup_timeout() -> TestResult {
    let launcher = ensure_mock_launcher()?;
    let gguf = create_dummy_gguf("broken.gguf")?;
    let spec = LlamaLaunchSpec::new(&gguf, 4096, None)?;

    let early_mgr = LlamaServerManager::new(LlamaServerConfig {
        binary_path: launcher.clone(),
        startup_timeout: Duration::from_secs(2),
        health_poll_interval: Duration::from_millis(20),
        shutdown_timeout: Duration::from_secs(1),
        extra_args: vec!["--mock-mode".to_owned(), "early-exit".to_owned()],
    })?;
    let early_err = early_mgr
        .ensure_running(spec.clone(), &CancellationToken::new())
        .await;
    assert!(matches!(
        &early_err,
        Err(CoreError::Backend { kind: BackendKind::LlamaServerLocal, message })
            if message.contains("insufficient VRAM")
    ));

    let hang_mgr = LlamaServerManager::new(LlamaServerConfig {
        binary_path: launcher,
        startup_timeout: Duration::from_millis(140),
        health_poll_interval: Duration::from_millis(25),
        shutdown_timeout: Duration::from_secs(1),
        extra_args: vec!["--mock-mode".to_owned(), "hang".to_owned()],
    })?;
    let hang_err = hang_mgr
        .ensure_running(spec, &CancellationToken::new())
        .await;
    assert!(matches!(
        &hang_err,
        Err(CoreError::Timeout(msg)) if msg.contains("stalled mmap")
    ));
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn reuses_identical_llama_server_and_terminates_on_model_switch() -> TestResult {
    let launcher = ensure_mock_launcher()?;
    let model_a = create_dummy_gguf("alpha.gguf")?;
    let model_b = create_dummy_gguf("beta.gguf")?;

    let manager = LlamaServerManager::new(LlamaServerConfig {
        binary_path: launcher,
        startup_timeout: Duration::from_secs(5),
        health_poll_interval: Duration::from_millis(25),
        shutdown_timeout: Duration::from_secs(2),
        extra_args: Vec::new(),
    })?;

    let plan_a = OffloadPlan {
        n_gpu_layers: 20,
        total_layers: 32,
        estimated_vram_bytes: 4_000_000_000,
        fits_entirely_in_vram: false,
    };
    let spec_a = LlamaLaunchSpec::new(&model_a, 4096, Some(plan_a))?;
    let url_a1 = manager
        .ensure_running(spec_a.clone(), &CancellationToken::new())
        .await?;
    let url_a2 = manager
        .ensure_running(spec_a, &CancellationToken::new())
        .await?;
    assert_eq!(url_a1, url_a2);

    let spec_b = LlamaLaunchSpec::new(&model_b, 8192, None)?;
    let url_b = manager
        .ensure_running(spec_b, &CancellationToken::new())
        .await?;
    assert_ne!(url_a1, url_b);
    assert!(reqwest::get(format!("{url_a1}/health")).await.is_err());

    manager.shutdown().await?;
    assert!(manager.active_endpoint().await.is_none());
    assert!(reqwest::get(format!("{url_b}/health")).await.is_err());
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn dropping_manager_kills_child_process_on_exit() -> TestResult {
    let launcher = ensure_mock_launcher()?;
    let model = create_dummy_gguf("drop-exit.gguf")?;
    let spec = LlamaLaunchSpec::new(&model, 4096, None)?;

    let url = {
        let manager = LlamaServerManager::new(LlamaServerConfig {
            binary_path: launcher,
            startup_timeout: Duration::from_secs(5),
            health_poll_interval: Duration::from_millis(25),
            shutdown_timeout: Duration::from_secs(1),
            extra_args: Vec::new(),
        })?;
        let started_url = manager
            .ensure_running(spec, &CancellationToken::new())
            .await?;
        assert!(reqwest::get(format!("{started_url}/health")).await.is_ok());
        started_url
    };

    for _ in 0..20 {
        if reqwest::get(format!("{url}/health")).await.is_err() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    Err("expected dropped LlamaServerManager to kill child process".into())
}

#[tokio::test]
async fn unified_provider_routes_ollama_and_openai_endpoints() -> TestResult {
    let ollama_server = MockHttpServer::start(vec![
        MockReply::Json {
            status: "200 OK",
            body: "{\"models\":[{\"name\":\"deepseek-r1:7b\"}]}".to_owned(),
        },
        MockReply::SseChunks {
            chunks: vec![
                b"data: {\"choices\":[{\"delta\":{\"content\":\"from-ollama\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_vec(),
            ],
            chunk_delay: Duration::ZERO,
        },
    ])
    .await?;

    let openai_server = MockHttpServer::start(vec![MockReply::SseChunks {
        chunks: vec![
            b"data: {\"choices\":[{\"delta\":{\"content\":\"from-openai\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_vec(),
        ],
        chunk_delay: Duration::ZERO,
    }])
    .await?;

    let provider = UnifiedInferenceProvider::new(BackendConfig {
        default_kind: BackendKind::Ollama,
        ollama: EndpointConfig::new(&ollama_server.base_url),
        openai_compatible: EndpointConfig::new(&openai_server.base_url).with_api_key("sk-1"),
        ..BackendConfig::default()
    })?;

    let ollama_models = provider.list_models().await?;
    assert_eq!(ollama_models.len(), 1);
    assert!(ollama_models[0].supports_reasoning);

    let t1 = stream_first_token(&provider, BackendKind::Ollama, "deepseek-r1:7b", "", None).await?;
    assert_eq!(t1, "from-ollama");
    let t2 =
        stream_first_token(&provider, BackendKind::OpenAiCompatible, "gpt-4o", "", None).await?;
    assert_eq!(t2, "from-openai");
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn unified_provider_spawns_and_streams_local_llama() -> TestResult {
    let launcher = ensure_mock_launcher()?;
    let local_gguf = create_dummy_gguf("qwen-local.gguf")?;

    let provider = UnifiedInferenceProvider::new(BackendConfig {
        default_kind: BackendKind::LlamaServerLocal,
        llama_server: LlamaServerConfig {
            binary_path: launcher,
            startup_timeout: Duration::from_secs(5),
            health_poll_interval: Duration::from_millis(25),
            shutdown_timeout: Duration::from_secs(2),
            extra_args: Vec::new(),
        },
        local_models_dir: local_gguf.parent().map(Path::to_path_buf),
        ..BackendConfig::default()
    })?;

    provider.health_check().await?;
    let local_models = provider.list_models().await?;
    assert!(local_models.iter().any(|m| m.id == "qwen-local"));

    let offload = Some(OffloadPlan {
        n_gpu_layers: 28,
        total_layers: 28,
        estimated_vram_bytes: 5_000_000_000,
        fits_entirely_in_vram: true,
    });
    let local_text = stream_first_token(
        &provider,
        BackendKind::LlamaServerLocal,
        "qwen-local",
        &local_gguf.display().to_string(),
        offload,
    )
    .await?;
    assert_eq!(local_text, "model=qwen-local ctx=4096 ngl=999");

    provider.shutdown().await?;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn vram_saver_passes_flash_attn_and_kv_cache_flags_and_auto_enables_fa() -> TestResult {
    let launcher = ensure_mock_launcher()?;
    let model = create_dummy_gguf("vram-saver.gguf")?;
    let manager = LlamaServerManager::new(LlamaServerConfig {
        binary_path: launcher,
        startup_timeout: Duration::from_secs(5),
        health_poll_interval: Duration::from_millis(25),
        shutdown_timeout: Duration::from_secs(2),
        extra_args: Vec::new(),
    })?;

    // Selecting Q8_0 with flash_attention=false must auto-enable --flash-attn on.
    let spec_q8 = LlamaLaunchSpec::new(&model, 16_384, None)?
        .with_vram_saver(false, yali_core::KvCacheQuant::Q8_0);
    assert!(spec_q8.effective_flash_attention());
    let _url = manager
        .ensure_running(spec_q8, &CancellationToken::new())
        .await?;
    let (_, base_url, api_key) = manager
        .active_endpoint_with_key()
        .await
        .ok_or("missing active endpoint")?;
    let props: serde_json::Value = reqwest::Client::new()
        .get(format!("{base_url}/props"))
        .bearer_auth(&api_key)
        .send()
        .await?
        .json()
        .await?;
    assert_eq!(props["fa"], "on");
    assert_eq!(props["ctk"], "q8_0");
    assert_eq!(props["ctv"], "q8_0");

    // Switching to FP16 with flash_attention=false relaunches with --flash-attn off and default KV.
    let spec_f16 = LlamaLaunchSpec::new(&model, 16_384, None)?
        .with_vram_saver(false, yali_core::KvCacheQuant::F16);
    let _url2 = manager
        .ensure_running(spec_f16, &CancellationToken::new())
        .await?;
    let (_, base_url2, api_key2) = manager
        .active_endpoint_with_key()
        .await
        .ok_or("missing active endpoint")?;
    let props2: serde_json::Value = reqwest::Client::new()
        .get(format!("{base_url2}/props"))
        .bearer_auth(&api_key2)
        .send()
        .await?
        .json()
        .await?;
    assert_eq!(props2["fa"], "off");
    assert_eq!(props2["ctk"], "none");
    assert_eq!(props2["ctv"], "none");

    manager.shutdown().await?;
    Ok(())
}
