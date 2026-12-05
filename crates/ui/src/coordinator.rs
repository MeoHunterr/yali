use std::collections::HashMap;
use std::sync::Arc;

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use iced::{Subscription, stream};
use tokio::sync::mpsc;
use yali_backend::{MpscEventSink, UnifiedInferenceProvider};
use yali_core::{
    BackendKind, CancellationToken, CoreError, HardwareProbe, HardwareProfile, InferenceProvider,
    OffloadPlan, RequestId, StreamEvent,
};
use yali_hardware::SystemHardwareProbe;
use yali_hub::{DownloadManager, HubClient};
use yali_storage::SqliteRepository;

use crate::coordinator_bootstrap::{
    build_provider, load_bootstrap_repo_data, open_repository, seed_missing_offloads,
};
use crate::coordinator_hub::{init_hub_services, spawn_download_event_bridge};
use crate::coordinator_server::{ServerRuntime, init_server_runtime};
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
        let (hub_tx, mut hub_rx) = mpsc::channel(256);
        let (output_tx, events_rx) = futures_mpsc::channel(256);
        let sink = Arc::new(MpscEventSink::new(stream_tx));
        let mut worker = CoordinatorWorker::new_headless(repo, provider, sink, hub_tx).await?;
        let task = tokio::spawn(async move {
            let mut output = output_tx;
            worker
                .run_loop(&mut cmd_rx, &mut stream_rx, &mut hub_rx, &mut output)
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
    pub(crate) hub_client: HubClient,
    pub(crate) download_manager: DownloadManager,
    pub(crate) hub_events_tx: mpsc::Sender<CoordinatorEvent>,
    pub(crate) server_rt: ServerRuntime,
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
    async fn bootstrap(
        sink: Arc<MpscEventSink>,
        hub_events_tx: mpsc::Sender<CoordinatorEvent>,
    ) -> Result<(Self, BootstrapSnapshot), String> {
        let repo = open_repository().await?;
        let (settings, mut offload_plans, conversations, models, hf_token) =
            load_bootstrap_repo_data(&repo).await;
        let hardware = tokio::task::spawn_blocking(|| SystemHardwareProbe.probe())
            .await
            .ok()
            .and_then(Result::ok);
        seed_missing_offloads(&models, hardware.as_ref(), &mut offload_plans);

        let (hub_client, download_manager) =
            init_hub_services(&repo, hf_token.clone()).map_err(|e| e.to_string())?;
        let downloads = download_manager
            .restore_persisted()
            .await
            .unwrap_or_default();
        spawn_download_event_bridge(
            download_manager.subscribe(),
            hub_events_tx.clone(),
            hardware.clone(),
        );
        let unified = build_provider(&settings).map_err(|e| e.to_string())?;
        let llama_ok = unified
            .health_check_for(BackendKind::LlamaServerLocal)
            .await
            .is_ok();
        let server_rt = init_server_runtime(&repo, &offload_plans, hub_events_tx.clone())
            .map_err(|e| e.to_string())?;
        let provider: Arc<dyn InferenceProvider> = Arc::new(unified.clone());
        let prompt_presets = repo
            .list_prompt_presets()
            .await
            .unwrap_or_else(|_| yali_core::SystemPromptPreset::builtin_presets());
        let sampling_profiles = repo
            .list_sampling_profiles()
            .await
            .unwrap_or_else(|_| yali_core::SamplingProfile::builtin_profiles());
        let snapshot = BootstrapSnapshot {
            conversations,
            models,
            offload_plans: offload_plans.iter().map(|(k, v)| (k.clone(), *v)).collect(),
            hardware: hardware.clone(),
            settings: settings.clone(),
            downloads,
            hf_token,
            llama_binary_available: llama_ok,
            prompt_presets,
            sampling_profiles,
        };
        let worker = Self {
            repo,
            provider,
            unified_provider: Some(unified),
            settings,
            hardware,
            offload_plans,
            active_cancels: HashMap::new(),
            in_flight_turns: HashMap::new(),
            stream_sink: sink,
            hub_client,
            download_manager,
            hub_events_tx,
            server_rt,
        };
        Ok((worker, snapshot))
    }

    async fn new_headless(
        repo: SqliteRepository,
        provider: Arc<dyn InferenceProvider>,
        sink: Arc<MpscEventSink>,
        hub_events_tx: mpsc::Sender<CoordinatorEvent>,
    ) -> Result<Self, CoreError> {
        let settings = repo
            .load_setting::<StudioSettings>(SETTINGS_KEY)
            .await?
            .unwrap_or_default();
        let offload_plans = repo
            .load_setting::<HashMap<String, OffloadPlan>>(OFFLOAD_KEY)
            .await?
            .unwrap_or_default();
        let (hub_client, download_manager) = init_hub_services(&repo, None)?;
        let server_rt = init_server_runtime(&repo, &offload_plans, hub_events_tx.clone())?;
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
            hub_client,
            download_manager,
            hub_events_tx,
            server_rt,
        })
    }

    async fn run_loop(
        &mut self,
        cmd_rx: &mut mpsc::Receiver<CoordinatorCommand>,
        stream_rx: &mut mpsc::Receiver<StreamEvent>,
        hub_rx: &mut mpsc::Receiver<CoordinatorEvent>,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) {
        loop {
            tokio::select! {
                biased;
                Some(first_ev) = stream_rx.recv() => {
                    self.forward_coalesced_events(first_ev, stream_rx, output).await;
                }
                Some(hub_ev) = hub_rx.recv() => {
                    self.forward_hub_event(hub_ev, output).await;
                }
                Some(cmd) = cmd_rx.recv() => {
                    self.handle_command(cmd, output).await;
                }
                else => break,
            }
        }
        if let Some(srv) = self.server_rt.api_server.take() {
            srv.stop().await;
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
                sync_messages,
            } => {
                self.start_stream(*conversation, *request, sync_messages)
                    .await
            }
            CoordinatorCommand::StartHubDownload {
                download_id,
                summary,
                option,
            } => {
                self.start_hub_download(download_id, *summary, *option)
                    .await
            }
            CoordinatorCommand::SaveHubSettings {
                hf_token,
                default_models_dir,
            } => {
                self.save_hub_settings(hf_token, default_models_dir, output)
                    .await
            }
            CoordinatorCommand::OpenFilePicker {
                target,
                initial_dir,
            } => {
                self.dispatch_file_picker(target, initial_dir);
                Ok(())
            }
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
                mmproj_path,
                display_name,
                supports_reasoning,
                context_length,
            } => {
                self.register_gguf(
                    path,
                    mmproj_path,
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
                supports_vision,
            } => {
                self.save_remote_endpoint(
                    backend,
                    base_url,
                    api_key,
                    explicit_model_id,
                    supports_vision,
                    output,
                )
                .await
            }
            CoordinatorCommand::DeleteModel { model_id } => self.delete_model_entry(model_id).await,
            CoordinatorCommand::SaveOffloadPlan { model_id, plan } => {
                self.offload_plans.insert(model_id, plan);
                self.sync_shared_offloads();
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
            other => self.execute_studio_command(other, output).await,
        }
    }
}
