use crate::message::{BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent};
use crate::state::AppState;

impl AppState {
    pub(crate) fn handle_coordinator_event(&mut self, event: CoordinatorEvent) {
        match event {
            CoordinatorEvent::Ready(tx) => self.coordinator_tx = Some(tx),
            CoordinatorEvent::Bootstrapped(snapshot) => self.apply_bootstrap(*snapshot),
            CoordinatorEvent::HardwareUpdated(profile) => {
                self.server.sync_hardware_recommendation(Some(&profile));
                self.hardware = Some(profile);
                self.hub.rebuild_result_cache(self.hardware.as_ref());
            }
            CoordinatorEvent::ModelsUpdated {
                models,
                offload_plans,
                mmproj_sizes,
                notice,
            } => self.apply_models_updated(models, offload_plans, mmproj_sizes, notice),
            CoordinatorEvent::ModelRegistered {
                model,
                offload_plan,
                mmproj_size_bytes,
                notice,
            } => self.apply_registered_model(model, offload_plan, mmproj_size_bytes, notice),
            CoordinatorEvent::ModelLoadFinished {
                display_name,
                load_seq,
                error,
                ..
            } => self.handle_model_load_finished(display_name, load_seq, error),
            CoordinatorEvent::SearchCompleted {
                query,
                matching_ids,
            } => {
                if query == self.search_query {
                    self.fts_matched_ids = Some(matching_ids.into_iter().collect());
                }
            }
            CoordinatorEvent::SettingsSaved {
                settings,
                llama_binary_available,
                notice,
            } => {
                self.llama_binary_input
                    .clone_from(&settings.llama_binary_path);
                self.server.engine_configured = llama_binary_available;
                self.settings_ui.sync_from_settings(&settings);
                self.settings = settings;
                self.show_notice(notice);
            }
            CoordinatorEvent::Error(err) => {
                self.hub.search_loading = false;
                self.hub.details_loading = false;
                self.show_error(err);
            }
            other => self.handle_studio_or_hub_event(other),
        }
    }

    fn handle_studio_or_hub_event(&mut self, event: CoordinatorEvent) {
        match event {
            CoordinatorEvent::PresetsUpdated {
                prompt_presets,
                sampling_profiles,
                notice,
            } => {
                self.studio.prompt_presets = prompt_presets;
                self.studio.sampling_profiles = sampling_profiles;
                self.show_notice(notice);
            }
            CoordinatorEvent::AttachmentLoaded(att) => {
                if self.studio.pending_attachments.len() >= yali_core::MAX_ATTACHMENTS_PER_TURN {
                    self.show_error(format!(
                        "Maximum {} attachments per turn reached.",
                        yali_core::MAX_ATTACHMENTS_PER_TURN
                    ));
                } else {
                    self.studio.pending_attachments.push(att);
                }
            }
            CoordinatorEvent::MessageRetrievalApplied {
                conversation_id,
                message_id,
                content,
                badges,
            } => {
                if let Some(conv) = self
                    .conversations
                    .iter_mut()
                    .find(|c| c.id == conversation_id)
                    && let Some(msg) = conv.messages.iter_mut().find(|m| m.id == message_id)
                {
                    msg.content.clone_from(&content);
                }
                if self.active_conversation_id.as_ref() == Some(&conversation_id)
                    && let Some(entry) = self
                        .active_entries
                        .iter_mut()
                        .find(|e| e.message.id == message_id)
                {
                    entry.message.content = content;
                    entry.retrieval_badges = badges;
                }
            }
            CoordinatorEvent::ClipboardImageLoaded(img) => {
                self.handle_clipboard_image_loaded(img);
            }
            CoordinatorEvent::ConversationExported { path, format } => {
                self.show_notice(format!("Exported .{format} conversation to {path}"));
            }
            CoordinatorEvent::PathPicked { target, path } => self.apply_picked_path(target, path),
            other => self.handle_settings_coordinator_event(other),
        }
    }

    fn handle_settings_coordinator_event(&mut self, event: CoordinatorEvent) {
        match event {
            CoordinatorEvent::UpdateCheckFinished(status) => {
                self.settings_ui.update_status = status;
            }
            CoordinatorEvent::OllamaPingFinished { ok, detail } => {
                self.settings_ui.ollama_ping_in_flight = false;
                self.settings_ui.ollama_ping_status = Some((ok, detail));
            }
            CoordinatorEvent::EngineStderrTailLoaded(tail) => {
                self.settings_ui.stderr_tail = tail;
            }
            CoordinatorEvent::ModelIdleUnloaded { notice } => {
                if let Some(prev) = self.active_model_id.take() {
                    self.layout.ejected_model_id = Some(prev);
                }
                self.settings.active_model_id = None;
                self.show_notice(notice);
                self.dispatch(CoordinatorCommand::Core(
                    yali_core::AppCommand::ProbeHardware,
                ));
            }
            other => self.handle_hub_coordinator_event(other),
        }
    }

    fn apply_bootstrap(&mut self, snapshot: BootstrapSnapshot) {
        self.server.apply_bootstrap_settings(
            &snapshot.settings,
            snapshot.hardware.as_ref(),
            snapshot.llama_binary_available,
        );
        self.conversations = snapshot.conversations;
        self.models = snapshot.models;
        self.offload_plans = snapshot.offload_plans.into_iter().collect();
        self.mmproj_sizes = snapshot.mmproj_sizes.into_iter().collect();
        self.hardware = snapshot.hardware;
        self.hub.rebuild_result_cache(self.hardware.as_ref());
        self.hub.downloads = snapshot.downloads;
        self.hub.hf_token_configured = snapshot.hf_token.is_some();
        self.hf_token_input = snapshot.hf_token.unwrap_or_default();
        if !snapshot.prompt_presets.is_empty() {
            self.studio.prompt_presets = snapshot.prompt_presets;
        }
        if !snapshot.sampling_profiles.is_empty() {
            self.studio.sampling_profiles = snapshot.sampling_profiles;
        }
        self.apply_bootstrap_settings(snapshot.settings);
        self.storage_warning = snapshot.storage_warning;
        if let Some(warning) = self.storage_warning.clone() {
            self.show_error(warning);
        }
        if self.active_conversation_id.is_none() {
            self.active_conversation_id = self.conversations.first().map(|c| c.id.clone());
            if let Some(params) = self.active_conversation().map(|c| c.params.clone()) {
                self.studio.sync_inputs_from_params(&params);
            }
            self.rebuild_active_entries();
        }
        self.handle_pending_open_gguf();
    }

    fn handle_pending_open_gguf(&mut self) {
        let Some(path) = self.pending_open_gguf.take() else {
            return;
        };
        self.active_view = crate::message::ActiveView::Library;
        if let Some(existing) = self.models.iter().find(|m| {
            if cfg!(windows) {
                m.location.eq_ignore_ascii_case(&path)
            } else {
                m.location == path
            }
        }) {
            let name = existing.display_name.clone();
            self.gguf_path_input.clear();
            self.show_notice(format!("Opened '{name}' in Library"));
            return;
        }
        self.gguf_path_input.clone_from(&path);
        let context_length = self
            .settings
            .resolve_context_length_for(None, self.hardware.as_ref());
        self.dispatch(CoordinatorCommand::RegisterGguf {
            path,
            mmproj_path: None,
            display_name: None,
            supports_reasoning: false,
            context_length,
        });
    }

    fn apply_bootstrap_settings(&mut self, mut settings: crate::message::StudioSettings) {
        self.default_models_dir_input
            .clone_from(&settings.default_models_dir);
        self.llama_binary_input
            .clone_from(&settings.llama_binary_path);
        self.remote_url_input.clone_from(&settings.ollama_url);
        self.remote_api_key_input = settings.openai_api_key.clone().unwrap_or_default();

        let last_used = settings
            .last_used_model_id
            .clone()
            .or_else(|| settings.active_model_id.clone())
            .filter(|id| self.models.iter().any(|m| &m.id == id));
        self.active_model_id = if settings.auto_load_last_model {
            last_used.clone()
        } else {
            None
        };
        self.layout.ejected_model_id = None;
        settings.last_used_model_id = last_used;
        settings.active_model_id.clone_from(&self.active_model_id);
        self.settings_ui.sync_from_settings(&settings);
        self.settings = settings;
        self.studio.default_params = self
            .settings
            .default_generation_params(self.active_model(), self.hardware.as_ref());
    }
}
