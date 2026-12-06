use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use tokio::sync::mpsc;
use yali_backend::{
    BackendConfig, EndpointConfig, LlamaServerConfig, MpscEventSink, UnifiedInferenceProvider,
    resolve_llama_server_binary,
};
use yali_core::{BackendKind, CoreError, HardwareProfile, ModelDescriptor, OffloadPlan};
use yali_hardware::plan_offload;
use yali_storage::SqliteRepository;

use crate::coordinator::{CoordinatorWorker, OFFLOAD_KEY, SETTINGS_KEY};
use crate::message::{CoordinatorEvent, StudioSettings, UiMessage};

pub(crate) async fn run_coordinator_task(mut output: futures_mpsc::Sender<UiMessage>) {
    let (cmd_tx, mut cmd_rx) = mpsc::channel(256);
    let _ = output
        .send(UiMessage::Coordinator(CoordinatorEvent::Ready(cmd_tx)))
        .await;

    let (stream_tx, mut stream_rx) = mpsc::channel(512);
    let (hub_tx, mut hub_rx) = mpsc::channel(256);
    let sink: Arc<MpscEventSink> = Arc::new(MpscEventSink::new(stream_tx));

    let mut worker = match CoordinatorWorker::bootstrap(sink, hub_tx).await {
        Ok((worker, snapshot)) => {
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
) -> (
    StudioSettings,
    HashMap<String, OffloadPlan>,
    Vec<yali_core::Conversation>,
    Vec<ModelDescriptor>,
    Option<String>,
) {
    let mut settings = repo
        .load_setting::<StudioSettings>(SETTINGS_KEY)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    if let Ok(Some(saved_bin)) = repo.load_llama_binary_path().await {
        settings.llama_binary_path = saved_bin;
    }
    normalize_configured_llama_binary(&mut settings);
    let offload_plans = repo
        .load_setting::<HashMap<String, OffloadPlan>>(OFFLOAD_KEY)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    let conversations = repo.list_conversations().await.unwrap_or_default();
    let models = repo.list_models().await.unwrap_or_default();
    let hf_token = repo.load_hf_token().await.ok().flatten();
    (settings, offload_plans, conversations, models, hf_token)
}

pub(crate) fn seed_missing_offloads(
    models: &[ModelDescriptor],
    hardware: Option<&HardwareProfile>,
    offload_plans: &mut HashMap<String, OffloadPlan>,
) {
    for model in models {
        if let Some(gguf) = &model.gguf
            && !offload_plans.contains_key(&model.id)
        {
            let computed = hardware
                .and_then(|hw| plan_offload(hw, gguf, gguf.context_length).ok())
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
    if cfg!(target_os = "windows")
        && let Ok(appdata) = std::env::var("LOCALAPPDATA")
        && !appdata.trim().is_empty()
    {
        return Some(Path::new(&appdata).join("yali").join("yali.db"));
    }
    let home = std::env::var("HOME").ok()?;
    if cfg!(target_os = "macos") {
        Some(Path::new(&home).join("Library/Application Support/yali/yali.db"))
    } else {
        Some(Path::new(&home).join(".local/share/yali/yali.db"))
    }
}

pub(crate) fn build_provider(
    settings: &StudioSettings,
) -> Result<UnifiedInferenceProvider, CoreError> {
    let mut openai = EndpointConfig::new(&settings.openai_url);
    if let Some(key) = &settings.openai_api_key {
        openai = openai.with_api_key(key);
    }
    UnifiedInferenceProvider::new(BackendConfig {
        default_kind: BackendKind::LlamaServerLocal,
        llama_server: LlamaServerConfig {
            binary_path: PathBuf::from(&settings.llama_binary_path),
            ..LlamaServerConfig::default()
        },
        local_models_dir: None,
        ollama: EndpointConfig::new(&settings.ollama_url),
        openai_compatible: openai,
    })
}

fn normalize_configured_llama_binary(settings: &mut StudioSettings) {
    let trimmed = settings.llama_binary_path.trim();
    if trimmed.is_empty() || trimmed == "llama-server" || trimmed == "llama-server.exe" {
        if let Some(resolved) = resolve_llama_server_binary(Path::new("llama-server")) {
            settings.llama_binary_path = resolved.to_string_lossy().into_owned();
        } else {
            settings.llama_binary_path.clear();
        }
    } else if let Some(resolved) = resolve_llama_server_binary(Path::new(trimmed)) {
        settings.llama_binary_path = resolved.to_string_lossy().into_owned();
    }
}
