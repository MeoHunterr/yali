use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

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
use yali_hardware::plan_offload_with_mmproj;
use yali_storage::SqliteRepository;

use crate::coordinator::{CoordinatorWorker, OFFLOAD_KEY, SETTINGS_KEY};
use crate::coordinator_mmproj::collect_mmproj_sizes;
use crate::coordinator_signal::spawn_os_signal_handler;
#[cfg(test)]
pub(crate) use crate::coordinator_signal::trigger_graceful_shutdown;
use crate::message::{BootstrapSnapshot, CoordinatorEvent, StudioSettings, UiMessage};

pub(crate) struct BootstrapRepoData {
    pub settings: StudioSettings,
    pub offload_plans: HashMap<String, OffloadPlan>,
    pub mmproj_sizes: Vec<(String, u64)>,
    pub conversations: Vec<Conversation>,
    pub models: Vec<ModelDescriptor>,
    pub hf_token: Option<String>,
    pub storage_warning: Option<String>,
}

pub(crate) async fn run_coordinator_task(mut output: futures_mpsc::Sender<UiMessage>) {
    #[cfg(target_os = "linux")]
    tokio::task::spawn_blocking(crate::linux_desktop::ensure_xdg_integration);

    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();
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
            if let Some(first_conv) = snapshot.conversations.first() {
                worker.sync_engine_spec(
                    first_conv.params.context_length,
                    first_conv.params.flash_attention,
                    first_conv.params.kv_cache_quant,
                );
            }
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

pub(crate) async fn load_bootstrap_repo_data(
    repo: &SqliteRepository,
    storage_warning: Option<String>,
) -> BootstrapRepoData {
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
        mmproj_sizes: Vec::new(),
        conversations,
        models,
        hf_token,
        storage_warning,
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
        mmproj_sizes: data.mmproj_sizes,
        hardware,
        settings: data.settings.clone(),
        downloads,
        hf_token: data.hf_token,
        llama_binary_available,
        prompt_presets,
        sampling_profiles,
        storage_warning: data.storage_warning,
    };
    (snapshot, data.settings, data.offload_plans)
}

pub(crate) async fn reconcile_and_seed_models(
    repo: &SqliteRepository,
    data: &mut BootstrapRepoData,
    hardware: Option<&HardwareProfile>,
) {
    let _ = crate::coordinator_resync::resync_registered_models(
        repo,
        &mut data.models,
        &mut data.offload_plans,
        hardware,
    )
    .await;
    seed_missing_offloads(data, hardware).await;
}

pub(crate) async fn seed_missing_offloads(
    data: &mut BootstrapRepoData,
    hardware: Option<&HardwareProfile>,
) {
    data.mmproj_sizes = collect_mmproj_sizes(&data.models).await;
    let mmproj_map: HashMap<&str, u64> = data
        .mmproj_sizes
        .iter()
        .map(|(id, sz)| (id.as_str(), *sz))
        .collect();
    let default_ctx = GenerationParams::default().context_length;
    for model in &data.models {
        if let Some(gguf) = &model.gguf
            && !data.offload_plans.contains_key(&model.id)
        {
            let ctx = default_ctx.min(gguf.context_length.max(1));
            let mmproj_bytes = if model.is_vision_capable() {
                mmproj_map.get(model.id.as_str()).copied().unwrap_or(0)
            } else {
                0
            };
            let computed = hardware
                .and_then(|hw| plan_offload_with_mmproj(hw, gguf, ctx, mmproj_bytes).ok())
                .unwrap_or(OffloadPlan {
                    n_gpu_layers: 0,
                    total_layers: gguf.block_count.saturating_add(1),
                    estimated_vram_bytes: 0,
                    fits_entirely_in_vram: false,
                });
            data.offload_plans.insert(model.id.clone(), computed);
        }
    }
}

pub(crate) async fn open_repository() -> Result<(SqliteRepository, Option<String>), String> {
    open_repository_at(resolve_database_path()).await
}

pub(crate) async fn open_repository_at(
    db_path: Option<PathBuf>,
) -> Result<(SqliteRepository, Option<String>), String> {
    let warning = match db_path {
        Some(path) => match SqliteRepository::connect(&path).await {
            Ok(repo) => return Ok((repo, None)),
            Err(err) => {
                tracing::error!(
                    path = %path.display(),
                    error = %err,
                    "failed to open persistent SQLite database; falling back to ephemeral in-memory database"
                );
                format!(
                    "Persistent database failed to open — running in temporary memory only (changes will not be saved): {err} ({})",
                    path.display()
                )
            }
        },
        None => {
            tracing::error!(
                "failed to resolve persistent SQLite database path; falling back to ephemeral in-memory database"
            );
            "Persistent storage path could not be resolved. Running in temporary memory only — changes will not be saved.".to_owned()
        }
    };
    let repo = SqliteRepository::open_in_memory().map_err(|e| e.to_string())?;
    Ok((repo, Some(warning)))
}

fn resolve_database_path() -> Option<PathBuf> {
    if let Ok(override_path) = std::env::var("YALI_DB_PATH")
        && !override_path.trim().is_empty()
    {
        return Some(PathBuf::from(override_path));
    }
    crate::message_types::resolve_yali_data_dir().map(|root| root.join("yali.db"))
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

pub(crate) async fn init_bootstrap_provider(
    settings: &StudioSettings,
) -> Result<(UnifiedInferenceProvider, bool), String> {
    let unified = build_provider(settings).map_err(|e| e.to_string())?;
    let _ = unified.llama_manager().try_adopt_warm().await;
    let llama_ok = unified
        .health_check_for(BackendKind::LlamaServerLocal)
        .await
        .is_ok();
    Ok((unified, llama_ok))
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
    let defaults = GenerationParams::default();
    let params = conversations
        .first()
        .filter(|c| c.model_id.as_deref() == Some(model.id.as_str()))
        .map_or(&defaults, |c| &c.params);
    let vision_enabled = params.vision_enabled && model.is_vision_capable();
    let plan = worker.offload_plans.get(&model.id).copied();
    let Ok(spec) = LlamaLaunchSpec::new(&model.location, ctx_len, plan)
        .and_then(|s| s.with_mmproj_if_enabled(model.mmproj_path.as_deref(), vision_enabled))
        .map(|s| s.with_vram_saver(params.flash_attention, params.kv_cache_quant))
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
