use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use iced::{Subscription, stream};
use tokio::sync::mpsc;
use yali_backend::{
    BackendConfig, EndpointConfig, LlamaServerConfig, MpscEventSink, UnifiedInferenceProvider,
};
use yali_core::{
    BackendKind, CancellationToken, CoreError, HardwareProbe, HardwareProfile, InferenceProvider,
    ModelDescriptor, OffloadPlan, RequestId, StreamEvent,
};
use yali_hardware::{SystemHardwareProbe, plan_offload};
use yali_storage::SqliteRepository;

use crate::coordinator_turns::InFlightTurn;
use crate::message::{
    BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent, StudioSettings, UiMessage,
};

pub(crate) const SETTINGS_KEY: &str = "studio_settings";
pub(crate) const OFFLOAD_KEY: &str = "offload_plans";

pub struct CoordinatorHandle {
    pub cmd_tx: mpsc::Sender<CoordinatorCommand>,
    pub events_rx: futures_mpsc::Receiver<UiMessage>,
    task: tokio::task::JoinHandle<()>,
}

impl CoordinatorHandle {
    pub async fn spawn_headless(
        repo: SqliteRepository,
        provider: Arc<dyn InferenceProvider>,
    ) -> Result<Self, CoreError> {
        let (cmd_tx, mut cmd_rx) = mpsc::channel(256);
        let (stream_tx, mut stream_rx) = mpsc::channel(512);
        let (output_tx, events_rx) = futures_mpsc::channel(256);
        let sink = Arc::new(MpscEventSink::new(stream_tx));
        let mut worker = CoordinatorWorker::new_headless(repo, provider, sink).await?;
        let task = tokio::spawn(async move {
            let mut output = output_tx;
            worker
                .run_loop(&mut cmd_rx, &mut stream_rx, &mut output)
                .await;
        });
        Ok(Self {
            cmd_tx,
            events_rx,
            task,
        })
    }
}

impl Drop for CoordinatorHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub fn subscription() -> Subscription<UiMessage> {
    Subscription::run(connect)
}

fn connect() -> impl futures::Stream<Item = UiMessage> {
    stream::channel(256, async |mut output| {
        let (cmd_tx, mut cmd_rx) = mpsc::channel(256);
        let _ = output
            .send(UiMessage::Coordinator(CoordinatorEvent::Ready(cmd_tx)))
            .await;

        let (stream_tx, mut stream_rx) = mpsc::channel(512);
        let sink: Arc<MpscEventSink> = Arc::new(MpscEventSink::new(stream_tx));

        let mut worker = match CoordinatorWorker::bootstrap(sink).await {
            Ok((worker, snapshot)) => {
                let _ = output
                    .send(UiMessage::Coordinator(CoordinatorEvent::Bootstrapped(
                        snapshot,
                    )))
                    .await;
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
            .run_loop(&mut cmd_rx, &mut stream_rx, &mut output)
            .await;
    })
}

pub(crate) struct CoordinatorWorker {
    pub(crate) repo: SqliteRepository,
    pub(crate) provider: Arc<dyn InferenceProvider>,
    pub(crate) unified_provider: Option<UnifiedInferenceProvider>,
    pub(crate) settings: StudioSettings,
    pub(crate) hardware: Option<HardwareProfile>,
    pub(crate) offload_plans: HashMap<String, OffloadPlan>,
    pub(crate) active_cancels: HashMap<RequestId, CancellationToken>,
    pub(crate) in_flight_turns: HashMap<RequestId, InFlightTurn>,
    pub(crate) stream_sink: Arc<MpscEventSink>,
}

impl Drop for CoordinatorWorker {
    fn drop(&mut self) {
        for token in self.active_cancels.values() {
            token.cancel();
        }
        if let Some(unified) = &self.unified_provider {
            unified.llama_manager().kill_active_now();
        }
    }
}

impl CoordinatorWorker {
    async fn bootstrap(sink: Arc<MpscEventSink>) -> Result<(Self, BootstrapSnapshot), String> {
        let repo = open_repository().await?;
        let settings = repo
            .load_setting::<StudioSettings>(SETTINGS_KEY)
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        let mut offload_plans = repo
            .load_setting::<HashMap<String, OffloadPlan>>(OFFLOAD_KEY)
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        let conversations = repo.list_conversations().await.unwrap_or_default();
        let models = repo.list_models().await.unwrap_or_default();
        let hardware = tokio::task::spawn_blocking(|| SystemHardwareProbe.probe())
            .await
            .ok()
            .and_then(Result::ok);
        seed_missing_offloads(&models, hardware.as_ref(), &mut offload_plans);

        let unified = build_provider(&settings).map_err(|e| e.to_string())?;
        let provider: Arc<dyn InferenceProvider> = Arc::new(unified.clone());
        let snapshot = BootstrapSnapshot {
            conversations,
            models,
            offload_plans: offload_plans.iter().map(|(k, v)| (k.clone(), *v)).collect(),
            hardware: hardware.clone(),
            settings: settings.clone(),
        };
        Ok((
            Self {
                repo,
                provider,
                unified_provider: Some(unified),
                settings,
                hardware,
                offload_plans,
                active_cancels: HashMap::new(),
                in_flight_turns: HashMap::new(),
                stream_sink: sink,
            },
            snapshot,
        ))
    }

    async fn new_headless(
        repo: SqliteRepository,
        provider: Arc<dyn InferenceProvider>,
        sink: Arc<MpscEventSink>,
    ) -> Result<Self, CoreError> {
        let settings = repo
            .load_setting::<StudioSettings>(SETTINGS_KEY)
            .await?
            .unwrap_or_default();
        let offload_plans = repo
            .load_setting::<HashMap<String, OffloadPlan>>(OFFLOAD_KEY)
            .await?
            .unwrap_or_default();
        Ok(Self {
            repo,
            provider,
            unified_provider: None,
            settings,
            hardware: None,
            offload_plans,
            active_cancels: HashMap::new(),
            in_flight_turns: HashMap::new(),
            stream_sink: sink,
        })
    }

    async fn run_loop(
        &mut self,
        cmd_rx: &mut mpsc::Receiver<CoordinatorCommand>,
        stream_rx: &mut mpsc::Receiver<StreamEvent>,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) {
        loop {
            tokio::select! {
                biased;
                Some(first_ev) = stream_rx.recv() => {
                    self.forward_coalesced_events(first_ev, stream_rx, output).await;
                }
                Some(cmd) = cmd_rx.recv() => {
                    self.handle_command(cmd, output).await;
                }
                else => break,
            }
        }
        if let Some(unified) = &self.unified_provider {
            let _ = unified.shutdown().await;
        }
    }

    async fn handle_command(
        &mut self,
        cmd: CoordinatorCommand,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) {
        if let Err(err) = self.execute_command(cmd, output).await {
            tracing::warn!("coordinator error: {err}");
            let _ = output
                .send(UiMessage::Coordinator(CoordinatorEvent::Error(err)))
                .await;
        }
    }

    async fn execute_command(
        &mut self,
        cmd: CoordinatorCommand,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        match cmd {
            CoordinatorCommand::Core(core_cmd) => self.handle_core_command(core_cmd, output).await,
            CoordinatorCommand::SaveConversation(c) => self
                .repo
                .save_conversation(&c)
                .await
                .map_err(|e| e.to_string()),
            CoordinatorCommand::PersistMessage(m) => self
                .repo
                .append_message(&m)
                .await
                .map_err(|e| e.to_string()),
            CoordinatorCommand::SearchConversations { query } => {
                self.search_conversations(query, output).await
            }
            CoordinatorCommand::StartChatStream {
                conversation,
                request,
            } => self.start_stream(*conversation, *request).await,
            other => self.execute_registry_command(other, output).await,
        }
    }

    async fn execute_registry_command(
        &mut self,
        cmd: CoordinatorCommand,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        match cmd {
            CoordinatorCommand::RegisterGguf {
                path,
                display_name,
                supports_reasoning,
                context_length,
            } => {
                self.register_gguf(
                    path,
                    display_name,
                    supports_reasoning,
                    context_length,
                    output,
                )
                .await
            }
            CoordinatorCommand::SaveRemoteEndpoint {
                backend,
                base_url,
                api_key,
                explicit_model_id,
            } => {
                self.save_remote_endpoint(backend, base_url, api_key, explicit_model_id, output)
                    .await
            }
            CoordinatorCommand::DeleteModel { model_id } => self.delete_model_entry(model_id).await,
            CoordinatorCommand::SaveOffloadPlan { model_id, plan } => {
                self.offload_plans.insert(model_id, plan);
                self.repo
                    .save_setting(OFFLOAD_KEY, &self.offload_plans)
                    .await
                    .map_err(|e| e.to_string())
            }
            CoordinatorCommand::SaveLlamaBinaryPath { binary_path } => {
                self.update_llama_binary(binary_path, output).await
            }
            CoordinatorCommand::SaveActiveModel { model_id } => {
                self.settings.active_model_id = model_id;
                self.repo
                    .save_setting(SETTINGS_KEY, &self.settings)
                    .await
                    .map_err(|e| e.to_string())
            }
            _ => Ok(()),
        }
    }
}

fn seed_missing_offloads(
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

async fn open_repository() -> Result<SqliteRepository, String> {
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
