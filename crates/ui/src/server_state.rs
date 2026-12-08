use std::collections::VecDeque;
use std::fmt;

use yali_core::{
    ApiRequestLog, ApiServerConfig, ApiServerStatus, AppCommand, BackendKind,
    DEFAULT_API_SERVER_PORT, EngineBackend, EngineInstallPhase, EngineInstallProgress,
    HardwareProfile,
};

use crate::message::{
    CoordinatorCommand, CoordinatorEvent, ServerSnippetTab, StudioSettings, UiMessage,
};
use crate::state::AppState;

const MAX_API_LOGS: usize = 250;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineBackendOption(pub EngineBackend);

impl EngineBackendOption {
    pub const ALL: [Self; 2] = [Self(EngineBackend::Vulkan), Self(EngineBackend::Cpu)];
}

impl fmt::Display for EngineBackendOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            EngineBackend::Vulkan => f.write_str("Vulkan"),
            EngineBackend::Cuda => f.write_str("CUDA"),
            EngineBackend::Cpu => f.write_str("CPU"),
        }
    }
}

pub struct ServerUiState {
    pub engine_configured: bool,
    pub engine_backend: EngineBackendOption,
    pub engine_backend_user_selected: bool,
    pub engine_install: Option<EngineInstallProgress>,
    pub status: ApiServerStatus,
    pub port_input: String,
    pub api_key_input: String,
    pub running_api_key: Option<String>,
    pub enable_cors: bool,
    pub copied_endpoint: bool,
    pub copied_api_key: bool,
    pub copied_snippet: bool,
    pub snippet_tab: ServerSnippetTab,
    pub test_in_flight: bool,
    pub last_test_summary: Option<(bool, String)>,
    pub logs: VecDeque<ApiRequestLog>,
}

impl fmt::Debug for ServerUiState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let key_dbg = (!self.api_key_input.is_empty()).then_some("<redacted>");
        f.debug_struct("ServerUiState")
            .field("engine_configured", &self.engine_configured)
            .field("engine_backend", &self.engine_backend)
            .field("status", &self.status)
            .field("port_input", &self.port_input)
            .field("api_key_input", &key_dbg)
            .field("enable_cors", &self.enable_cors)
            .field("logs_len", &self.logs.len())
            .finish()
    }
}

impl Default for ServerUiState {
    fn default() -> Self {
        Self {
            engine_configured: true,
            engine_backend: EngineBackendOption(EngineBackend::Vulkan),
            engine_backend_user_selected: false,
            engine_install: None,
            status: ApiServerStatus::default(),
            port_input: DEFAULT_API_SERVER_PORT.to_string(),
            api_key_input: String::new(),
            running_api_key: None,
            enable_cors: false,
            copied_endpoint: false,
            copied_api_key: false,
            copied_snippet: false,
            snippet_tab: ServerSnippetTab::default(),
            test_in_flight: false,
            last_test_summary: None,
            logs: VecDeque::new(),
        }
    }
}

impl ServerUiState {
    pub fn is_installing_engine(&self) -> bool {
        self.engine_install
            .as_ref()
            .is_some_and(|p| p.phase.is_active())
    }

    pub fn effective_port(&self) -> u16 {
        if self.status.running {
            self.status.port
        } else {
            self.port_input
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|&p| p > 0)
                .unwrap_or(DEFAULT_API_SERVER_PORT)
        }
    }

    pub fn effective_api_key(&self) -> Option<&str> {
        if self.status.running {
            self.running_api_key.as_deref()
        } else {
            let trimmed = self.api_key_input.trim();
            (!trimmed.is_empty()).then_some(trimmed)
        }
    }

    pub fn endpoint_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.effective_port())
    }

    pub fn has_unapplied_changes(&self) -> bool {
        if !self.status.running {
            return false;
        }
        let port_changed = self
            .port_input
            .trim()
            .parse::<u16>()
            .ok()
            .is_none_or(|p| p != self.status.port);
        let cors_changed = self.enable_cors != self.status.enable_cors;
        let draft_key = {
            let trimmed = self.api_key_input.trim();
            (!trimmed.is_empty()).then_some(trimmed)
        };
        let auth_changed = draft_key.is_some() != self.status.require_api_key
            || (self.running_api_key.as_deref() != draft_key
                && (self.running_api_key.is_some() || self.status.require_api_key));
        port_changed || cors_changed || auth_changed
    }

    pub fn sync_hardware_recommendation(&mut self, hardware: Option<&HardwareProfile>) {
        if !self.engine_backend_user_selected {
            let rec = EngineBackend::recommended_for(hardware);
            self.engine_backend = EngineBackendOption(rec);
        }
    }

    pub fn apply_bootstrap_settings(
        &mut self,
        settings: &StudioSettings,
        hardware: Option<&HardwareProfile>,
        llama_binary_available: bool,
    ) {
        self.engine_configured = llama_binary_available;
        self.port_input = settings.api_server_port.to_string();
        self.enable_cors = settings.api_server_cors;
        self.api_key_input = settings.api_server_key.clone().unwrap_or_default();
        self.status.port = settings.api_server_port;
        self.status.enable_cors = settings.api_server_cors;
        self.status.require_api_key = settings
            .api_server_key
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        self.sync_hardware_recommendation(hardware);
    }
}

impl AppState {
    pub fn needs_local_engine_for_chat(&self) -> bool {
        if self.server.is_installing_engine() {
            return true;
        }
        if self.server.engine_configured {
            return false;
        }
        let active_is_local = self.active_model_id.as_deref().is_some_and(|id| {
            self.models
                .iter()
                .any(|m| m.id == id && m.backend == BackendKind::LlamaServerLocal)
        });
        let has_only_local = !self.models.is_empty()
            && self
                .models
                .iter()
                .all(|m| m.backend == BackendKind::LlamaServerLocal);
        active_is_local || has_only_local
    }

    pub(crate) fn handle_server_sync_message(&mut self, message: UiMessage) {
        match message {
            UiMessage::EngineBackendSelected(backend) => {
                self.server.engine_backend = EngineBackendOption(backend);
                self.server.engine_backend_user_selected = true;
            }
            UiMessage::InstallEngine => {
                if self.server.is_installing_engine() {
                    return;
                }
                let chosen = self.server.engine_backend.0;
                self.clear_toast();
                self.server.engine_install = Some(EngineInstallProgress {
                    phase: EngineInstallPhase::ResolvingRelease,
                    release_tag: None,
                    asset_name: None,
                    backend: chosen,
                    downloaded_bytes: 0,
                    total_bytes: None,
                    speed_bps: 0,
                    installed_binary_path: None,
                    version_output: None,
                    error: None,
                });
                self.dispatch(CoordinatorCommand::Core(AppCommand::InstallEngine {
                    backend: Some(chosen),
                }));
            }
            UiMessage::ServerPortInputChanged(val) => {
                self.server.port_input = val;
                self.server.copied_endpoint = false;
                self.server.copied_snippet = false;
            }
            UiMessage::ServerApiKeyInputChanged(val) => {
                self.server.api_key_input = val;
                self.server.copied_api_key = false;
                self.server.copied_snippet = false;
            }
            UiMessage::ServerCorsToggled(val) => self.server.enable_cors = val,
            UiMessage::GenerateServerApiKey => {
                self.dispatch(CoordinatorCommand::GenerateServerApiKey);
            }
            UiMessage::SelectServerSnippetTab(tab) => {
                self.server.snippet_tab = tab;
                self.server.copied_snippet = false;
            }
            UiMessage::SendServerTestRequest => self.trigger_server_test_request(),
            UiMessage::ToggleApiServer => self.toggle_api_server(),
            UiMessage::ClearServerLogs => {
                self.server.logs.clear();
                self.server.last_test_summary = None;
            }
            _ => {}
        }
    }

    fn toggle_api_server(&mut self) {
        if self.server.status.running {
            self.dispatch(CoordinatorCommand::Core(AppCommand::StopApiServer));
            return;
        }
        let Ok(port) = self.server.port_input.trim().parse::<u16>() else {
            self.show_error("Server port must be a valid TCP port (1..=65535).");
            return;
        };
        if port == 0 {
            self.show_error("Server port must be between 1 and 65535.");
            return;
        }
        let api_key = {
            let trimmed = self.server.api_key_input.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        };
        if let Some(ref key) = api_key
            && let Err(msg) = validate_studio_server_api_key(key)
        {
            self.show_error(msg);
            return;
        }
        let config = ApiServerConfig {
            port,
            enable_cors: self.server.enable_cors,
            api_key,
        };
        if let Err(err) = config.validate() {
            self.show_error(err.to_string());
            return;
        }
        self.clear_toast();
        self.server.copied_endpoint = false;
        self.server.running_api_key = config.api_key.clone();
        self.dispatch(CoordinatorCommand::Core(AppCommand::StartApiServer {
            config,
        }));
    }

    pub(crate) fn handle_server_coordinator_event(&mut self, event: CoordinatorEvent) {
        match event {
            CoordinatorEvent::EngineInstallUpdated(progress) => {
                self.apply_engine_install_update(progress);
            }
            CoordinatorEvent::ApiServerStatusChanged { status, notice } => {
                if !status.running {
                    self.server.running_api_key = None;
                    self.server.test_in_flight = false;
                }
                self.server.port_input = status.port.to_string();
                self.server.status = status;
                self.server.copied_endpoint = false;
                self.server.copied_snippet = false;
                if let Some(msg) = notice {
                    self.show_notice(msg);
                } else {
                    self.clear_toast();
                }
            }
            CoordinatorEvent::ApiRequestLogged(entry) => {
                self.server.logs.push_front(entry);
                while self.server.logs.len() > MAX_API_LOGS {
                    let _ = self.server.logs.pop_back();
                }
            }
            CoordinatorEvent::ServerApiKeyGenerated(key) => {
                self.server.api_key_input = key;
                self.server.copied_api_key = false;
                self.server.copied_snippet = false;
                self.show_notice("Generated new Model Server API key");
            }
            CoordinatorEvent::ServerTestCompleted {
                status,
                latency_ms,
                preview,
                error,
            } => self.apply_server_test_completed(status, latency_ms, preview, error),
            _ => {}
        }
    }

    fn apply_engine_install_update(&mut self, progress: EngineInstallProgress) {
        if progress.phase == EngineInstallPhase::Completed {
            if let Some(bin_path) = &progress.installed_binary_path {
                self.llama_binary_input.clone_from(bin_path);
                self.settings.llama_binary_path.clone_from(bin_path);
            }
            self.server.engine_configured = true;
            let ver = progress
                .version_output
                .as_deref()
                .unwrap_or("llama-server ready");
            self.show_notice(format!(
                "Installed llama-server ({}) — {ver}",
                progress.backend
            ));
        } else if progress.phase == EngineInstallPhase::Failed
            && let Some(err) = &progress.error
        {
            self.show_error(err);
        }
        self.server.engine_install = Some(progress);
    }

    fn apply_server_test_completed(
        &mut self,
        status: u16,
        latency_ms: u64,
        preview: Option<String>,
        error: Option<String>,
    ) {
        self.server.test_in_flight = false;
        if (200..=299).contains(&status) {
            let detail = preview
                .as_deref()
                .map_or_else(String::new, |p| format!(" · \"{p}\""));
            let summary = format!("HTTP {status} · {latency_ms} ms{detail}");
            self.server.last_test_summary = Some((true, summary.clone()));
            self.show_notice(format!("Test request succeeded ({summary})"));
        } else {
            let msg = error.unwrap_or_else(|| format!("HTTP {status}"));
            let summary = format!("HTTP {status} · {latency_ms} ms · {msg}");
            self.server.last_test_summary = Some((false, summary));
            self.show_error(format!("Test request failed: {msg}"));
        }
    }
}

pub(crate) fn validate_studio_server_api_key(raw: &str) -> Result<(), &'static str> {
    if raw.chars().any(|ch| {
        ch.is_control() || ch.is_whitespace() || matches!(ch, '"' | '\'' | '\\' | '$' | '`')
    }) {
        return Err(
            "API key must not contain whitespace, control chars, quotes, backslashes, '$', or backticks.",
        );
    }
    Ok(())
}
