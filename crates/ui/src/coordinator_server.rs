use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use tokio::sync::{broadcast, mpsc};
use yali_backend::{
    HttpStreamClient, LlamaServerConfig, LlamaServerManager, LocalApiServer, VramSaverConfig,
    generate_server_api_key, send_loopback_test_request,
};
use yali_core::{
    ApiRequestLog, ApiServerConfig, ApiServerStatus, CoreError, EngineBackend, EngineInstallPhase,
    EngineInstallProgress, GenerationParams, KvCacheQuant, MAX_CONTEXT_LENGTH, OffloadPlan,
};
use yali_hub::{EngineInstaller, EngineInstallerConfig};
use yali_storage::SqliteRepository;

use crate::coordinator::{CoordinatorWorker, SETTINGS_KEY};
use crate::message::{CoordinatorEvent, UiMessage};

pub(crate) struct ServerRuntime {
    pub engine_installer: EngineInstaller,
    pub shared_offloads: Arc<RwLock<HashMap<String, OffloadPlan>>>,
    pub vram_saver: VramSaverConfig,
    pub default_ctx_size: u32,
    pub default_vision_enabled: bool,
    pub api_server: Option<LocalApiServer>,
    pub running_api_key: Option<String>,
    pub api_log_tx: mpsc::Sender<ApiRequestLog>,
    pub install_in_flight: Arc<AtomicBool>,
}

pub(crate) fn init_server_runtime(
    repo: &SqliteRepository,
    offload_plans: &HashMap<String, OffloadPlan>,
    hub_events_tx: mpsc::Sender<CoordinatorEvent>,
) -> Result<ServerRuntime, CoreError> {
    let config = EngineInstallerConfig::new(resolve_engine_install_dir());
    let engine_installer = EngineInstaller::new(config, Arc::new(repo.clone()))?;
    spawn_engine_event_bridge(engine_installer.subscribe(), hub_events_tx.clone());

    let (api_log_tx, mut api_log_rx) = mpsc::channel(256);
    tokio::spawn(async move {
        while let Some(entry) = api_log_rx.recv().await {
            if hub_events_tx
                .send(CoordinatorEvent::ApiRequestLogged(entry))
                .await
                .is_err()
            {
                break;
            }
        }
    });

    Ok(ServerRuntime {
        engine_installer,
        shared_offloads: Arc::new(RwLock::new(offload_plans.clone())),
        vram_saver: VramSaverConfig::default(),
        default_ctx_size: GenerationParams::default().context_length,
        default_vision_enabled: GenerationParams::default().vision_enabled,
        api_server: None,
        running_api_key: None,
        api_log_tx,
        install_in_flight: Arc::new(AtomicBool::new(false)),
    })
}

fn spawn_engine_event_bridge(
    mut rx: broadcast::Receiver<EngineInstallProgress>,
    tx: mpsc::Sender<CoordinatorEvent>,
) {
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(progress) => {
                    if tx
                        .send(CoordinatorEvent::EngineInstallUpdated(progress))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

pub fn resolve_engine_install_dir() -> PathBuf {
    if let Ok(override_dir) = std::env::var("YALI_ENGINE_DIR")
        && !override_dir.trim().is_empty()
    {
        return PathBuf::from(override_dir);
    }
    crate::message_types::resolve_yali_data_dir()
        .map_or_else(|| PathBuf::from("./engine"), |root| root.join("engine"))
}

impl CoordinatorWorker {
    pub(crate) fn sync_shared_offloads(&self) {
        let mut guard = match self.server_rt.shared_offloads.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.clone_from(&self.offload_plans);
    }

    pub(crate) fn sync_engine_spec(
        &mut self,
        ctx_size: u32,
        flash_attention: bool,
        kv_cache_quant: KvCacheQuant,
        vision_enabled: bool,
    ) {
        let cfg = VramSaverConfig::new(flash_attention, kv_cache_quant);
        let clamped_ctx = ctx_size.clamp(1, MAX_CONTEXT_LENGTH);
        self.server_rt.vram_saver = cfg;
        self.server_rt.default_ctx_size = clamped_ctx;
        self.server_rt.default_vision_enabled = vision_enabled;
        if let Some(srv) = &self.server_rt.api_server {
            srv.set_vram_saver(cfg);
            srv.set_default_ctx_size(clamped_ctx);
            srv.set_default_vision_enabled(vision_enabled);
        }
    }

    pub(crate) fn dispatch_engine_install(&self, preferred: Option<EngineBackend>) {
        if self
            .server_rt
            .install_in_flight
            .swap(true, Ordering::AcqRel)
        {
            return;
        }
        let installer = self.server_rt.engine_installer.clone();
        let hardware = self.hardware.clone();
        let flag = Arc::clone(&self.server_rt.install_in_flight);
        tokio::spawn(async move {
            let _ = installer.install(hardware.as_ref(), preferred).await;
            flag.store(false, Ordering::Release);
        });
    }

    pub(crate) async fn handle_completed_engine_install(&mut self, binary_path: &str) {
        self.settings.llama_binary_path = binary_path.to_owned();
        let _ = self.repo.save_setting(SETTINGS_KEY, &self.settings).await;
        let _ = self.update_llama_binary_provider().await;
    }

    pub(crate) async fn start_api_server(
        &mut self,
        config: ApiServerConfig,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        if let Some(prev) = self.server_rt.api_server.take() {
            prev.stop().await;
        }
        self.settings.api_server_port = config.port;
        self.settings.api_server_cors = config.enable_cors;
        self.settings.api_server_key.clone_from(&config.api_key);
        let _ = self.repo.save_setting(SETTINGS_KEY, &self.settings).await;
        self.sync_shared_offloads();

        let llama = match &self.unified_provider {
            Some(unified) => Arc::clone(unified.llama_manager()),
            None => {
                let mgr = LlamaServerManager::new(LlamaServerConfig {
                    binary_path: PathBuf::from(&self.settings.llama_binary_path),
                    ..LlamaServerConfig::default()
                })
                .map_err(|e| e.to_string())?;
                mgr.set_eject_on_exit(self.settings.eject_model_on_exit);
                Arc::new(mgr)
            }
        };
        let active_key = config.api_key.clone();
        let srv = LocalApiServer::start(
            config,
            Arc::new(self.repo.clone()),
            llama,
            Arc::clone(&self.server_rt.shared_offloads),
            self.server_rt.api_log_tx.clone(),
        )
        .await
        .map_err(|e| e.to_string())?;
        srv.set_vram_saver(self.server_rt.vram_saver);
        srv.set_default_ctx_size(self.server_rt.default_ctx_size);
        srv.set_default_vision_enabled(self.server_rt.default_vision_enabled);
        let status = srv.status();
        let endpoint = srv.endpoint_url();
        self.server_rt.api_server = Some(srv);
        self.server_rt.running_api_key = active_key;

        let _ = output
            .send(UiMessage::Coordinator(
                CoordinatorEvent::ApiServerStatusChanged {
                    status,
                    notice: Some(format!("Model Server listening on {endpoint}")),
                },
            ))
            .await;
        Ok(())
    }

    pub(crate) async fn stop_api_server(
        &mut self,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        if let Some(srv) = self.server_rt.api_server.take() {
            srv.stop().await;
        }
        self.server_rt.running_api_key = None;
        let status = ApiServerStatus {
            running: false,
            bind_addr: None,
            port: self.settings.api_server_port,
            enable_cors: self.settings.api_server_cors,
            require_api_key: self
                .settings
                .api_server_key
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
        };
        let _ = output
            .send(UiMessage::Coordinator(
                CoordinatorEvent::ApiServerStatusChanged {
                    status,
                    notice: Some("Stopped Model Server".to_owned()),
                },
            ))
            .await;
        Ok(())
    }

    pub(crate) async fn generate_new_server_api_key(
        &self,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let key = tokio::task::spawn_blocking(generate_server_api_key)
            .await
            .map_err(|e| format!("key generation task failed: {e}"))?
            .map_err(|e| e.to_string())?;
        let _ = output
            .send(UiMessage::Coordinator(
                CoordinatorEvent::ServerApiKeyGenerated(key),
            ))
            .await;
        Ok(())
    }

    pub(crate) fn dispatch_server_test_request(&self, model_id: String) -> Result<(), String> {
        let Some(srv) = self.server_rt.api_server.as_ref() else {
            return Err("Model Server is not running.".to_owned());
        };
        let port = srv.status().port;
        let api_key = self.server_rt.running_api_key.clone();
        let client = match &self.unified_provider {
            Some(unified) => unified.http_client().reqwest_client().clone(),
            None => HttpStreamClient::new()
                .map_err(|e| e.to_string())?
                .reqwest_client()
                .clone(),
        };
        let tx = self.hub_events_tx.clone();
        tokio::spawn(async move {
            let res =
                send_loopback_test_request(&client, port, api_key.as_deref(), &model_id).await;
            let _ = tx
                .send(CoordinatorEvent::ServerTestCompleted {
                    status: res.status,
                    latency_ms: res.latency_ms,
                    preview: res.reply_preview,
                    error: res.error,
                })
                .await;
        });
        Ok(())
    }

    pub(crate) async fn maybe_sync_engine_event(&mut self, event: &CoordinatorEvent) {
        if let CoordinatorEvent::EngineInstallUpdated(progress) = event
            && progress.phase == EngineInstallPhase::Completed
            && let Some(path) = &progress.installed_binary_path
        {
            self.handle_completed_engine_install(path).await;
        }
    }
}
