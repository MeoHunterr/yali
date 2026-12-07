use iced::Task;
use yali_core::{BackendKind, MAX_CONTEXT_LENGTH};

use crate::message::{CoordinatorCommand, UiMessage};
use crate::settings_state::{SettingsAction, UpdateCheckState};
use crate::state::AppState;
use crate::studio_sampling::MIN_CTX_SIZE;

impl AppState {
    pub(crate) fn handle_settings_action(&mut self, action: SettingsAction) -> Task<UiMessage> {
        match action {
            SettingsAction::CopyPath(path) => {
                self.show_notice(format!("Copied path: {path}"));
                iced::clipboard::write(path)
            }
            other => {
                self.handle_settings_sync(other);
                Task::none()
            }
        }
    }

    fn handle_settings_sync(&mut self, action: SettingsAction) {
        match action {
            SettingsAction::SelectCategory(cat) => {
                self.settings_ui.active_tab = cat;
                self.settings_ui.filter_query.clear();
            }
            SettingsAction::FilterChanged(q) => self.settings_ui.filter_query = q,
            SettingsAction::ClearFilter => self.settings_ui.filter_query.clear(),
            SettingsAction::ResetDefaults => self.reset_studio_settings_defaults(),
            SettingsAction::CheckForUpdates => {
                self.settings_ui.update_status = UpdateCheckState::Checking;
                self.dispatch(CoordinatorCommand::CheckForAppUpdates);
            }
            SettingsAction::OpenDirectory(path) => {
                self.dispatch(CoordinatorCommand::OpenLocalDirectory { path });
            }
            SettingsAction::SetAutoOpenDownloads(v) => {
                self.settings.auto_open_downloads_popover = v;
                self.persist_studio_settings();
            }
            SettingsAction::SetAlwaysShowPreload(v) => {
                self.settings.always_show_preload_panel = v;
                self.persist_studio_settings();
            }
            SettingsAction::SetConfirmBeforeDelete(v) => {
                self.settings.confirm_before_delete = v;
                self.persist_studio_settings();
            }
            other => self.handle_appearance_and_defaults_action(other),
        }
    }

    fn handle_appearance_and_defaults_action(&mut self, action: SettingsAction) {
        match action {
            SettingsAction::SetChatFontScale(scale) => {
                self.settings.chat_font_scale = scale;
                self.persist_studio_settings();
            }
            SettingsAction::SetMessageLayout(style) => {
                self.settings.message_layout_style = style;
                self.persist_studio_settings();
            }
            SettingsAction::SetExpandChatFullWidth(v) => {
                self.settings.expand_chat_full_width = v;
                self.persist_studio_settings();
            }
            SettingsAction::SetAutoScroll(v) => {
                self.settings.auto_scroll_while_generating = v;
                self.persist_studio_settings();
            }
            SettingsAction::SetExpandReasoningDefault(v) => {
                self.settings.expand_reasoning_by_default = v;
                self.rebuild_active_entries();
                self.persist_studio_settings();
            }
            SettingsAction::SetAutoCollapseReasoning(v) => {
                self.settings.auto_collapse_reasoning_on_answer = v;
                self.persist_studio_settings();
            }
            SettingsAction::SetRenderMarkdownDefault(v) => {
                self.settings.render_markdown_by_default = v;
                self.persist_studio_settings();
            }
            SettingsAction::SetShowMessageTelemetry(v) => {
                self.settings.show_message_telemetry = v;
                self.persist_studio_settings();
            }
            other => self.handle_model_defaults_action(other),
        }
    }

    fn handle_model_defaults_action(&mut self, action: SettingsAction) {
        match action {
            SettingsAction::SetContextLengthPolicy(policy) => {
                self.settings.context_length_policy = policy;
                self.sync_default_params_and_persist();
            }
            SettingsAction::SelectDefaultCtxPreset(ctx) => {
                let clamped = ctx.clamp(MIN_CTX_SIZE, MAX_CONTEXT_LENGTH);
                self.settings.default_context_length = clamped;
                self.settings_ui.default_ctx_input = clamped.to_string();
                self.sync_default_params_and_persist();
            }
            SettingsAction::DefaultCtxInputChanged(raw) => {
                self.settings_ui.default_ctx_input = raw;
            }
            SettingsAction::CommitDefaultCtxInput => self.commit_default_ctx_input(),
            SettingsAction::DefaultSystemPromptAction(act) => {
                self.settings_ui.default_system_prompt.perform(act);
            }
            SettingsAction::SaveDefaultSystemPrompt => {
                self.settings.default_system_prompt = self
                    .settings_ui
                    .default_system_prompt
                    .text()
                    .trim_end_matches(['\r', '\n'])
                    .to_owned();
                self.sync_default_params_and_persist();
                self.show_notice("Saved default system prompt");
            }
            SettingsAction::DefaultTemperatureChanged(v) => {
                self.settings.default_temperature = (v * 20.0).round() / 20.0;
            }
            SettingsAction::DefaultTopPChanged(v) => {
                self.settings.default_top_p = (v * 20.0).round() / 20.0;
            }
            SettingsAction::DefaultMinPChanged(v) => {
                self.settings.default_min_p = (v * 100.0).round() / 100.0;
            }
            SettingsAction::CommitDefaultSampling => self.sync_default_params_and_persist(),
            SettingsAction::SetDefaultThinking(v) => {
                self.settings.default_thinking_enabled = v;
                self.sync_default_params_and_persist();
            }
            SettingsAction::SetMaxImageDimension(limit) => {
                self.settings.max_image_dimension = limit;
                self.persist_studio_settings();
            }
            other => self.handle_runtime_hardware_integrations_action(other),
        }
    }

    fn handle_runtime_hardware_integrations_action(&mut self, action: SettingsAction) {
        match action {
            SettingsAction::SetIdleTtlEnabled(v) => {
                self.settings.idle_ttl_enabled = v;
                self.persist_studio_settings();
            }
            SettingsAction::SelectIdleTtlMinutes(mins) => {
                self.settings.idle_ttl_minutes = mins.clamp(1, 240);
                self.persist_studio_settings();
            }
            SettingsAction::ToggleStderrPreview => {
                self.settings_ui.stderr_expanded = !self.settings_ui.stderr_expanded;
                if self.settings_ui.stderr_expanded {
                    self.dispatch(CoordinatorCommand::FetchEngineStderrTail);
                }
            }
            SettingsAction::RefreshStderrPreview => {
                self.settings_ui.stderr_expanded = true;
                self.dispatch(CoordinatorCommand::FetchEngineStderrTail);
            }
            SettingsAction::CpuThreadsInputChanged(v) => self.settings_ui.cpu_threads_input = v,
            SettingsAction::SetCpuThreadsAuto => {
                self.settings.cpu_threads = None;
                self.settings_ui.cpu_threads_input.clear();
                self.persist_studio_settings();
                self.show_notice("CPU threads set to Auto (applies on next load)");
            }
            SettingsAction::CommitCpuThreads => self.commit_cpu_threads_input(),
            SettingsAction::SetDefaultFlashAttention(v) => {
                self.settings.default_flash_attention = v;
                if !v
                    && self
                        .settings
                        .default_kv_cache_quant
                        .requires_flash_attention()
                {
                    self.settings.default_kv_cache_quant = yali_core::KvCacheQuant::F16;
                }
                self.sync_default_params_and_persist();
            }
            SettingsAction::SetDefaultKvCacheQuant(q) => {
                self.settings.default_kv_cache_quant = q;
                if q.requires_flash_attention() {
                    self.settings.default_flash_attention = true;
                }
                self.sync_default_params_and_persist();
            }
            SettingsAction::SetMemoryGuardrail(mode) => {
                self.settings.memory_guardrail = mode;
                self.persist_studio_settings();
            }
            other => self.handle_integrations_action(other),
        }
    }

    fn handle_integrations_action(&mut self, action: SettingsAction) {
        match action {
            SettingsAction::OllamaUrlInputChanged(v) => self.settings_ui.ollama_url_input = v,
            SettingsAction::SaveOllamaUrl => {
                let url = self.settings_ui.ollama_url_input.trim().to_owned();
                if url.is_empty() {
                    self.show_error("Ollama URL must not be empty.");
                    return;
                }
                self.settings.ollama_url.clone_from(&url);
                self.dispatch(CoordinatorCommand::SaveRemoteEndpoint {
                    backend: BackendKind::Ollama,
                    base_url: url,
                    api_key: None,
                    explicit_model_id: None,
                    supports_vision: false,
                });
            }
            SettingsAction::TestOllamaConnection => {
                let url = self.settings_ui.ollama_url_input.trim().to_owned();
                if url.is_empty() {
                    self.show_error("Enter an Ollama endpoint URL to test.");
                    return;
                }
                self.settings_ui.ollama_ping_in_flight = true;
                self.settings_ui.ollama_ping_status = None;
                self.dispatch(CoordinatorCommand::TestOllamaEndpoint { base_url: url });
            }
            SettingsAction::OpenAiUrlInputChanged(v) => self.settings_ui.openai_url_input = v,
            SettingsAction::OpenAiKeyInputChanged(v) => self.settings_ui.openai_key_input = v,
            SettingsAction::SaveOpenAiCredentials => {
                let url = self.settings_ui.openai_url_input.trim().to_owned();
                if url.is_empty() {
                    self.show_error("OpenAI-compatible base URL must not be empty.");
                    return;
                }
                let key = {
                    let trimmed = self.settings_ui.openai_key_input.trim();
                    (!trimmed.is_empty()).then(|| trimmed.to_owned())
                };
                self.settings.openai_url.clone_from(&url);
                self.settings.openai_api_key.clone_from(&key);
                self.dispatch(CoordinatorCommand::SaveRemoteEndpoint {
                    backend: BackendKind::OpenAiCompatible,
                    base_url: url,
                    api_key: key,
                    explicit_model_id: None,
                    supports_vision: false,
                });
            }
            SettingsAction::SetAutoStartApiServer(v) => {
                self.settings.auto_start_api_server = v;
                self.persist_studio_settings();
            }
            _ => {}
        }
    }

    fn commit_default_ctx_input(&mut self) {
        let trimmed = self.settings_ui.default_ctx_input.trim();
        let Ok(parsed) = trimmed.parse::<u32>() else {
            self.show_error(format!(
                "Default context length must be an integer ({MIN_CTX_SIZE}..={MAX_CONTEXT_LENGTH})."
            ));
            return;
        };
        let clamped = parsed.clamp(MIN_CTX_SIZE, MAX_CONTEXT_LENGTH);
        self.settings.default_context_length = clamped;
        self.settings_ui.default_ctx_input = clamped.to_string();
        self.sync_default_params_and_persist();
    }

    fn commit_cpu_threads_input(&mut self) {
        let trimmed = self.settings_ui.cpu_threads_input.trim();
        if trimmed.is_empty() {
            self.settings.cpu_threads = None;
            self.persist_studio_settings();
            return;
        }
        let max_cores = self
            .hardware
            .as_ref()
            .map_or(256, |hw| hw.cpu_cores.max(1).max(64));
        let Ok(parsed) = trimmed.parse::<u32>() else {
            self.show_error("CPU threads must be a positive integer or blank for Auto.");
            return;
        };
        if parsed == 0 || parsed > max_cores {
            self.show_error(format!("CPU threads must be between 1 and {max_cores}."));
            return;
        }
        self.settings.cpu_threads = Some(parsed);
        self.settings_ui.cpu_threads_input = parsed.to_string();
        self.persist_studio_settings();
        self.show_notice(format!(
            "CPU threads set to {parsed} (applies on next load)"
        ));
    }

    fn reset_studio_settings_defaults(&mut self) {
        self.settings = self.settings.reset_preferences_preserving_paths();
        self.settings_ui.sync_from_settings(&self.settings);
        self.sync_default_params_and_persist();
        self.show_notice("Settings reset to defaults (paths & credentials preserved)");
    }

    fn sync_default_params_and_persist(&mut self) {
        self.studio.default_params = self
            .settings
            .default_generation_params(self.active_model(), self.hardware.as_ref());
        self.persist_studio_settings();
    }

    pub(crate) fn persist_studio_settings(&self) {
        self.dispatch(CoordinatorCommand::SaveStudioSettings(Box::new(
            self.settings.clone(),
        )));
    }
}
