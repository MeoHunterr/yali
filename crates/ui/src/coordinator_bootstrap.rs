use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use tokio::sync::{Notify, mpsc};
use yali_backend::{
    BackendConfig, EndpointConfig, LlamaLaunchSpec, LlamaServerConfig, MpscEventSink,
    UnifiedInferenceProvider, resolve_llama_server_binary_async,
};
use yali_core::{
    BackendKind, CancellationToken, Conversation, CoreError, DownloadJob, GenerationParams,
    HardwareProfile, MAX_CONTEXT_LENGTH, ModelDescriptor, OffloadPlan, SamplingProfile,
    SystemPromptPreset,
};
use yali_hardware::plan_offload;
use yali_storage::SqliteRepository;

use crate::coordinator::{CoordinatorWorker, OFFLOAD_KEY, SETTINGS_KEY};
use crate::message::{
    BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent, StudioSettings, UiMessage,
};

pub(crate) struct BootstrapRepoData {
    pub settings: StudioSettings,
    pub offload_plans: HashMap<String, OffloadPlan>,
    pub conversations: Vec<Conversation>,
    pub models: Vec<ModelDescriptor>,
    pub hf_token: Option<String>,
}

pub(crate) async fn run_coordinator_task(mut output: futures_mpsc::Sender<UiMessage>) {
    #[cfg(target_os = "linux")]
    tokio::task::spawn_blocking(crate::linux_desktop::ensure_xdg_integration);

    let (cmd_tx, mut cmd_rx) = mpsc::channel(256);
    let shutdown_done = Arc::new(Notify::new());
    spawn_os_signal_handler(cmd_tx.clone(), Arc::clone(&shutdown_done));

    let _ = output
        .send(UiMessage::Coordinator(CoordinatorEvent::Ready(cmd_tx)))
        .await;

    let (stream_tx, mut stream_rx) = mpsc::channel(512);
    let (hub_tx, mut hub_rx) = mpsc::channel(256);
    let sink: Arc<MpscEventSink> = Arc::new(MpscEventSink::new(stream_tx));

    let mut worker = match CoordinatorWorker::bootstrap(sink, hub_tx, Some(shutdown_done)).await {
        Ok((mut worker, snapshot)) => {
            maybe_warm_startup_model(&mut worker, &snapshot.models, &snapshot.conversations);
            let _ = output
                .send(UiMessage::Coordinator(CoordinatorEvent::Bootstrapped(
                    Box::new(snapshot),
                )))
                .await;
            let mode = worker.repo.load_theme_mode().await.unwrap_or_default();
            let loaded = CoordinatorEvent::ThemeModeLoaded(mode);
            let _ = output.send(UiMessage::Coordinator(loaded)).await;
            worker
        }
        Err(err) => {
            let _ = output
                .send(UiMessage::Coordinator(CoordinatorEvent::Error(err)))
                .await;
            return;
        }
    };

    worker
        .run_loop(&mut cmd_rx, &mut stream_rx, &mut hub_rx, &mut output)
        .await;
}

fn spawn_os_signal_handler(cmd_tx: mpsc::Sender<CoordinatorCommand>, shutdown_done: Arc<Notify>) {
    tokio::spawn(async move {
        if !wait_for_os_shutdown_signal().await {
            return;
        }
        trigger_graceful_shutdown(&cmd_tx, &shutdown_done, Duration::from_secs(6)).await;
        // Allow `iced::exit()` a short window to close cleanly before enforcing process termination.
        tokio::time::sleep(Duration::from_millis(500)).await;
        std::process::exit(0);
    });
}

pub(crate) async fn trigger_graceful_shutdown(
    cmd_tx: &mpsc::Sender<CoordinatorCommand>,
    shutdown_done: &Notify,
    wait_timeout: Duration,
) {
    // Enable `Notified` BEFORE sending `ShutdownForExit` so a fast coordinator completion
    // cannot wake before registration and stall until `wait_timeout`.
    let notified = shutdown_done.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    if cmd_tx
        .send(CoordinatorCommand::ShutdownForExit)
        .await
        .is_ok()
    {
        let _ = tokio::time::timeout(wait_timeout, notified).await;
    }
}

#[cfg(unix)]
async fn wait_for_os_shutdown_signal() -> bool {
    use tokio::signal::unix::{SignalKind, signal};

    let mut sigterm = match signal(SignalKind::terminate()) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let mut sigint = match signal(SignalKind::interrupt()) {
        Ok(s) => s,
        Err(_) => return false,
    };
    tokio::select! {
        _ = sigterm.recv() => true,
        _ = sigint.recv() => true,
    }
}

#[cfg(not(unix))]
async fn wait_for_os_shutdown_signal() -> bool {
    tokio::signal::ctrl_c().await.is_ok()
}

pub(crate) async fn load_bootstrap_repo_data(repo: &SqliteRepository) -> BootstrapRepoData {
    let mut settings = repo
        .load_setting::<StudioSettings>(SETTINGS_KEY)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    if let Ok(Some(saved_bin)) = repo.load_llama_binary_path().await {
        settings.llama_binary_path = saved_bin;
    }
    normalize_configured_llama_binary(&mut settings).await;
    let offload_plans = repo
        .load_setting::<HashMap<String, OffloadPlan>>(OFFLOAD_KEY)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    let conversations = repo.list_conversations().await.unwrap_or_default();
    let models = repo.list_models().await.unwrap_or_default();
    let hf_token = repo.load_hf_token().await.ok().flatten();

    let auto_load = repo.load_auto_load_last_model().await.unwrap_or(false);
    let eject_on_exit = repo.load_eject_model_on_exit().await.unwrap_or(true);
    let last_used = repo
        .load_last_used_model_id()
        .await
        .ok()
        .flatten()
        .or_else(|| settings.last_used_model_id.clone())
        .or_else(|| settings.active_model_id.clone());
    settings.auto_load_last_model = auto_load;
    settings.eject_model_on_exit = eject_on_exit;
    settings.last_used_model_id = last_used;
    settings.active_model_id = if auto_load {
        settings
            .last_used_model_id
            .clone()
            .filter(|id| models.iter().any(|m| &m.id == id))
    } else {
        None
    };
    BootstrapRepoData {
        settings,
        offload_plans,
        conversations,
        models,
        hf_token,
    }
}

pub(crate) async fn load_bootstrap_presets(
    repo: &SqliteRepository,
) -> (Vec<SystemPromptPreset>, Vec<SamplingProfile>) {
    let prompt_presets = repo
        .list_prompt_presets()
        .await
        .unwrap_or_else(|_| SystemPromptPreset::builtin_presets());
    let sampling_profiles = repo
        .list_sampling_profiles()
        .await
        .unwrap_or_else(|_| SamplingProfile::builtin_profiles());
    (prompt_presets, sampling_profiles)
}

pub(crate) fn build_bootstrap_snapshot(
    data: BootstrapRepoData,
    hardware: Option<HardwareProfile>,
    downloads: Vec<DownloadJob>,
    llama_binary_available: bool,
    prompt_presets: Vec<SystemPromptPreset>,
    sampling_profiles: Vec<SamplingProfile>,
) -> (
    BootstrapSnapshot,
    StudioSettings,
    HashMap<String, OffloadPlan>,
) {
    let snapshot = BootstrapSnapshot {
        conversations: data.conversations,
        models: data.models,
        offload_plans: data
            .offload_plans
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect(),
        hardware,
        settings: data.settings.clone(),
        downloads,
        hf_token: data.hf_token,
        llama_binary_available,
        prompt_presets,
        sampling_profiles,
    };
    (snapshot, data.settings, data.offload_plans)
}

pub(crate) fn seed_missing_offloads(
    models: &[ModelDescriptor],
    hardware: Option<&HardwareProfile>,
    offload_plans: &mut HashMap<String, OffloadPlan>,
) {
    let default_ctx = GenerationParams::default().context_length;
    for model in models {
        if let Some(gguf) = &model.gguf
            && !offload_plans.contains_key(&model.id)
        {
            let ctx = default_ctx.min(gguf.context_length.max(1));
            let computed = hardware
                .and_then(|hw| plan_offload(hw, gguf, ctx).ok())
                .unwrap_or(OffloadPlan {
                    n_gpu_layers: 0,
                    total_layers: gguf.block_count,
                    estimated_vram_bytes: 0,
                    fits_entirely_in_vram: false,
                });
            offload_plans.insert(model.id.clone(), computed);
        }
    }
}

pub(crate) async fn open_repository() -> Result<SqliteRepository, String> {
    if let Some(db_path) = resolve_database_path()
        && let Ok(repo) = SqliteRepository::connect(db_path).await
    {
        return Ok(repo);
    }
    SqliteRepository::open_in_memory().map_err(|e| e.to_string())
}

fn resolve_database_path() -> Option<PathBuf> {
    if let Ok(override_path) = std::env::var("YALI_DB_PATH")
        && !override_path.trim().is_empty()
    {
        return Some(PathBuf::from(override_path));
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        return Some(Path::new(&xdg).join("yali").join("yali.db"));
    }
    if cfg!(target_os = "windows") {
        if let Ok(appdata) = std::env::var("LOCALAPPDATA")
            && !appdata.trim().is_empty()
        {
            return Some(Path::new(&appdata).join("yali").join("yali.db"));
        }
        if let Ok(profile) = std::env::var("USERPROFILE")
            && !profile.trim().is_empty()
        {
            return Some(
                Path::new(&profile)
                    .join("AppData")
                    .join("Local")
                    .join("yali")
                    .join("yali.db"),
            );
        }
    }
    let home = std::env::var("HOME")
        .ok()
        .filter(|h| !h.trim().is_empty())?;
    if cfg!(target_os = "macos") {
        Some(Path::new(&home).join("Library/Application Support/yali/yali.db"))
    } else {
        Some(Path::new(&home).join(".local/share/yali/yali.db"))
    }
}

pub(crate) fn build_remote_endpoints(
    settings: &StudioSettings,
) -> (EndpointConfig, EndpointConfig) {
    let mut openai = EndpointConfig::new(&settings.openai_url);
    if let Some(key) = &settings.openai_api_key {
        openai = openai.with_api_key(key);
    }
    (EndpointConfig::new(&settings.ollama_url), openai)
}

pub(crate) fn build_provider(
    settings: &StudioSettings,
) -> Result<UnifiedInferenceProvider, CoreError> {
    let (ollama, openai) = build_remote_endpoints(settings);
    let provider = UnifiedInferenceProvider::new(BackendConfig {
        default_kind: BackendKind::LlamaServerLocal,
        llama_server: LlamaServerConfig {
            binary_path: PathBuf::from(&settings.llama_binary_path),
            ..LlamaServerConfig::default()
        },
        local_models_dir: None,
        ollama,
        openai_compatible: openai,
    })?;
    provider
        .llama_manager()
        .set_eject_on_exit(settings.eject_model_on_exit);
    Ok(provider)
}

pub(crate) fn resolve_startup_ctx_size(
    model: &ModelDescriptor,
    conversations: &[Conversation],
) -> u32 {
    let base_ctx = conversations
        .first()
        .filter(|c| c.model_id.as_deref() == Some(model.id.as_str()))
        .map_or(GenerationParams::default().context_length, |c| {
            c.params.context_length
        })
        .clamp(1, MAX_CONTEXT_LENGTH);
    model
        .gguf
        .as_ref()
        .map_or(base_ctx, |g| base_ctx.min(g.context_length.max(1)))
}

fn maybe_warm_startup_model(
    worker: &mut CoordinatorWorker,
    models: &[ModelDescriptor],
    conversations: &[Conversation],
) {
    if !worker.settings.auto_load_last_model {
        return;
    }
    let Some(active_id) = worker.settings.active_model_id.as_deref() else {
        return;
    };
    let Some(model) = models
        .iter()
        .find(|m| m.id == active_id && m.backend == BackendKind::LlamaServerLocal)
    else {
        return;
    };
    let Some(unified) = &worker.unified_provider else {
        return;
    };
    let ctx_len = resolve_startup_ctx_size(model, conversations);
    let vision_enabled = conversations
        .first()
        .filter(|c| c.model_id.as_deref() == Some(model.id.as_str()))
        .map_or(model.is_vision_capable(), |c| {
            c.params.vision_enabled && model.is_vision_capable()
        });
    let plan = worker.offload_plans.get(&model.id).copied();
    let Ok(spec) = LlamaLaunchSpec::new(&model.location, ctx_len, plan)
        .and_then(|s| s.with_mmproj_if_enabled(model.mmproj_path.as_deref(), vision_enabled))
    else {
        return;
    };
    let cancel = CancellationToken::new();
    worker.startup_warm_cancel = Some(cancel.clone());
    let manager = Arc::clone(unified.llama_manager());
    tokio::spawn(async move {
        let _ = manager.ensure_running(spec, &cancel).await;
    });
}

async fn normalize_configured_llama_binary(settings: &mut StudioSettings) {
    let trimmed = settings.llama_binary_path.trim().to_owned();
    if trimmed.is_empty() || trimmed == "llama-server" || trimmed == "llama-server.exe" {
        if let Some(resolved) =
            resolve_llama_server_binary_async(PathBuf::from("llama-server")).await
        {
            settings.llama_binary_path = resolved.to_string_lossy().into_owned();
        } else {
            settings.llama_binary_path.clear();
        }
    } else if let Some(resolved) = resolve_llama_server_binary_async(PathBuf::from(&trimmed)).await
    {
        settings.llama_binary_path = resolved.to_string_lossy().into_owned();
    }
}
