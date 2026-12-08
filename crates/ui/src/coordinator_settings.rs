use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use tokio::sync::mpsc;
use yali_backend::{EndpointConfig, HttpStreamClient};
use yali_core::{ApiServerConfig, BackendKind, StreamEvent};
use yali_hub::check_latest_app_release;

use crate::coordinator::{CoordinatorWorker, SETTINGS_KEY};
use crate::message::{CoordinatorCommand, CoordinatorEvent, StudioSettings, UiMessage};
use crate::settings_state::UpdateCheckState;

pub(crate) const IDLE_TTL_CHECK_INTERVAL: Duration = Duration::from_secs(10);

impl CoordinatorWorker {
    pub(crate) async fn run_loop(
        &mut self,
        cmd_rx: &mut mpsc::UnboundedReceiver<CoordinatorCommand>,
        stream_rx: &mut mpsc::Receiver<StreamEvent>,
        hub_rx: &mut mpsc::Receiver<CoordinatorEvent>,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) {
        let mut idle_tick = tokio::time::interval(IDLE_TTL_CHECK_INTERVAL);
        idle_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        idle_tick.tick().await;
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
                _ = idle_tick.tick() => {
                    self.maybe_evict_idle_model(output).await;
                }
                else => break,
            }
        }
        if let Some(srv) = self.server_rt.api_server.take() {
            srv.stop().await;
        }
        if self.settings.eject_model_on_exit
            && let Some(unified) = &self.unified_provider
        {
            let _ = unified.shutdown().await;
        }
    }

    pub(crate) async fn execute_settings_command(
        &mut self,
        cmd: crate::message::CoordinatorCommand,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        match cmd {
            crate::message::CoordinatorCommand::SaveStudioSettings(settings) => {
                self.save_studio_settings(*settings).await
            }
            crate::message::CoordinatorCommand::CheckForAppUpdates => {
                self.dispatch_update_check();
                Ok(())
            }
            crate::message::CoordinatorCommand::TestOllamaEndpoint { base_url } => {
                self.dispatch_ollama_ping(base_url);
                Ok(())
            }
            crate::message::CoordinatorCommand::FetchEngineStderrTail => {
                self.fetch_engine_stderr_tail(output).await
            }
            crate::message::CoordinatorCommand::OpenLocalDirectory { path } => {
                open_validated_local_directory(path).await
            }
            other => self.execute_studio_command(other, output).await,
        }
    }

    async fn save_studio_settings(&mut self, settings: StudioSettings) -> Result<(), String> {
        self.settings = settings;
        let _ = self
            .repo
            .save_auto_load_last_model(self.settings.auto_load_last_model)
            .await;
        let _ = self
            .repo
            .save_eject_model_on_exit(self.settings.eject_model_on_exit)
            .await;
        self.repo
            .save_setting(SETTINGS_KEY, &self.settings)
            .await
            .map_err(|e| e.to_string())?;
        if let Some(unified) = &self.unified_provider {
            let mgr = unified.llama_manager();
            let _ = mgr
                .sync_eject_on_exit(self.settings.eject_model_on_exit)
                .await;
            mgr.set_cpu_threads(self.settings.cpu_threads);
        }
        let default_ctx = self
            .settings
            .resolve_context_length_for(None, self.hardware.as_ref());
        self.sync_engine_spec(
            default_ctx,
            self.settings.default_flash_attention,
            self.settings.default_kv_cache_quant,
            self.server_rt.default_vision_enabled,
        );
        Ok(())
    }

    fn dispatch_update_check(&self) {
        let tx = self.hub_events_tx.clone();
        let current = env!("CARGO_PKG_VERSION").to_owned();
        tokio::spawn(async move {
            let status = match check_latest_app_release(&current).await {
                Ok(info) if info.update_available => UpdateCheckState::UpdateAvailable {
                    current: info.current_version,
                    latest: info.latest_version,
                    url: info.release_url,
                },
                Ok(info) => UpdateCheckState::UpToDate {
                    current: info.current_version,
                },
                Err(err) => UpdateCheckState::Failed(err.to_string()),
            };
            let _ = tx.send(CoordinatorEvent::UpdateCheckFinished(status)).await;
        });
    }

    fn dispatch_ollama_ping(&self, base_url: String) {
        let tx = self.hub_events_tx.clone();
        let http = self
            .unified_provider
            .as_ref()
            .map(|u| u.http_client().clone());
        tokio::spawn(async move {
            let client = match http {
                Some(c) => c,
                None => match HttpStreamClient::new() {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = tx
                            .send(CoordinatorEvent::OllamaPingFinished {
                                ok: false,
                                detail: e.to_string(),
                            })
                            .await;
                        return;
                    }
                },
            };
            let endpoint = EndpointConfig::new(base_url.trim());
            let ev = match client.list_models(BackendKind::Ollama, &endpoint).await {
                Ok(models) => CoordinatorEvent::OllamaPingFinished {
                    ok: true,
                    detail: format!("Connected · {} models available", models.len()),
                },
                Err(err) => CoordinatorEvent::OllamaPingFinished {
                    ok: false,
                    detail: err.to_string(),
                },
            };
            let _ = tx.send(ev).await;
        });
    }

    async fn fetch_engine_stderr_tail(
        &self,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let tail = match &self.unified_provider {
            Some(unified) => unified.llama_manager().read_stderr_tail(20).await,
            None => None,
        };
        let _ = output
            .send(UiMessage::Coordinator(
                CoordinatorEvent::EngineStderrTailLoaded(tail),
            ))
            .await;
        Ok(())
    }

    pub(crate) async fn maybe_evict_idle_model(
        &mut self,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) {
        if !self.settings.idle_ttl_enabled || self.settings.idle_ttl_minutes == 0 {
            return;
        }
        let Some(unified) = &self.unified_provider else {
            return;
        };
        let ttl = Duration::from_secs(u64::from(self.settings.idle_ttl_minutes) * 60);
        if unified
            .llama_manager()
            .evict_if_idle(ttl)
            .await
            .unwrap_or(false)
        {
            self.settings.active_model_id = None;
            let _ = self.repo.save_setting(SETTINGS_KEY, &self.settings).await;
            let mins = self.settings.idle_ttl_minutes;
            let _ = output
                .send(UiMessage::Coordinator(
                    CoordinatorEvent::ModelIdleUnloaded {
                        notice: format!("Unloaded idle model after {mins}m to free GPU VRAM"),
                    },
                ))
                .await;
        }
    }

    pub(crate) fn resolve_startup_engine_params(
        &self,
        conversations: &[yali_core::Conversation],
        target_model_id: Option<&str>,
    ) -> (u32, bool, yali_core::KvCacheQuant, bool) {
        let matching_conv = conversations
            .first()
            .filter(|c| target_model_id.is_none_or(|mid| c.model_id.as_deref() == Some(mid)));
        if let Some(conv) = matching_conv {
            return (
                conv.params.context_length,
                conv.params.flash_attention,
                conv.params.kv_cache_quant,
                conv.params.vision_enabled,
            );
        }
        let ctx = self
            .settings
            .resolve_context_length_for(None, self.hardware.as_ref());
        (
            ctx,
            self.settings.default_flash_attention,
            self.settings.default_kv_cache_quant,
            yali_core::GenerationParams::default().vision_enabled,
        )
    }

    pub(crate) fn sync_startup_engine_spec(&mut self, conversations: &[yali_core::Conversation]) {
        let target_model = self
            .settings
            .auto_load_last_model
            .then_some(self.settings.active_model_id.as_deref())
            .flatten();
        let (ctx, fa, kv, vision) = self.resolve_startup_engine_params(conversations, target_model);
        self.sync_engine_spec(ctx, fa, kv, vision);
    }

    pub(crate) async fn maybe_autostart_api_server(
        &mut self,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) {
        if !self.settings.auto_start_api_server {
            return;
        }
        let config = ApiServerConfig {
            port: self.settings.api_server_port,
            enable_cors: self.settings.api_server_cors,
            api_key: self.settings.api_server_key.clone(),
        };
        if let Err(err) = self.start_api_server(config, output).await {
            tracing::warn!("auto-start local API server failed: {err}");
        }
    }
}

pub(crate) async fn open_validated_local_directory(raw_path: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || open_validated_local_directory_sync(Path::new(&raw_path)))
        .await
        .map_err(|e| format!("open folder task failed: {e}"))?
}

fn open_validated_local_directory_sync(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("Directory path must be absolute.".to_owned());
    }
    if path.to_string_lossy().chars().any(|c| c.is_control()) {
        return Err("Directory path contains unsafe control characters.".to_owned());
    }
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("Directory does not exist ({}): {e}", path.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!(
            "Refusing to open non-directory or symlink path: {}",
            path.display()
        ));
    }
    let canonical = std::fs::canonicalize(path)
        .map_err(|e| format!("Failed resolving directory {}: {e}", path.display()))?;
    #[cfg(target_os = "linux")]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(&canonical);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(&canonical);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("explorer");
        c.arg(&canonical);
        c
    };
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to open directory {}: {e}", canonical.display()))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
