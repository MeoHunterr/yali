use yali_core::{
    AppCommand, BackendKind, GenerationParams, KvCacheQuant, ModelDescriptor, OffloadPlan,
};
use yali_hardware::{
    ManualOffloadOptions, estimate_kv_cache_total_bytes, estimate_manual_offload_with_options,
};

use crate::message::{ActiveView, CoordinatorCommand, RemoteBackendOption, UiMessage};
use crate::state::AppState;

impl AppState {
    pub(crate) fn apply_active_model(&mut self, model_id: String) {
        let Some(model) = self.models.iter().find(|m| m.id == model_id).cloned() else {
            return;
        };
        let reasoning_default = model.supports_reasoning && self.settings.default_thinking_enabled;
        let vision_default = model.is_vision_capable();
        let default_ctx = self
            .settings
            .resolve_context_length_for(Some(&model), self.hardware.as_ref());
        self.active_model_id = Some(model_id.clone());
        self.settings.active_model_id = Some(model_id.clone());
        self.settings.last_used_model_id = Some(model_id.clone());
        self.layout.ejected_model_id = None;
        self.layout.model_switcher_open = false;
        self.preload.clear();
        self.studio.default_params.context_length = default_ctx;
        self.studio.default_params.thinking_enabled = reasoning_default;
        self.studio.default_params.vision_enabled = vision_default;
        self.dispatch(CoordinatorCommand::SaveActiveModel {
            model_id: Some(model_id.clone()),
        });
        if let Some(conv_id) = self.active_conversation_id.clone() {
            let updated_conv =
                self.conversations
                    .iter_mut()
                    .find(|c| c.id == conv_id)
                    .map(|conv| {
                        conv.model_id = Some(model_id.clone());
                        conv.params.thinking_enabled = reasoning_default;
                        conv.params.vision_enabled = vision_default;
                        conv.clone()
                    });
            if let Some(conv) = updated_conv {
                self.dispatch(CoordinatorCommand::SaveConversation(conv));
            }
            self.dispatch(CoordinatorCommand::Core(AppCommand::SelectModel {
                conversation_id: conv_id,
                model_id,
            }));
        }
        self.dispatch_local_model_load(&model);
    }

    pub(crate) fn register_gguf_model(&mut self) {
        let path = self.gguf_path_input.trim().to_owned();
        if path.is_empty() {
            self.show_error("Enter or browse for a local .gguf file path.");
            return;
        }
        let mmproj_path = {
            let trimmed = self.studio.gguf_mmproj_input.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        };
        let display_name = {
            let trimmed = self.gguf_name_input.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        };
        let context_length = self
            .active_conversation()
            .map_or(4096, |c| c.params.context_length);
        self.clear_toast();
        self.dispatch(CoordinatorCommand::RegisterGguf {
            path,
            mmproj_path,
            display_name,
            supports_reasoning: self.gguf_supports_reasoning,
            context_length,
        });
    }

    pub(crate) fn update_offload_layers(&mut self, model_id: &str, n_gpu_layers: u32) {
        let model = self.models.iter().find(|m| m.id == model_id);
        let metadata = model.and_then(|m| m.gguf.as_ref());
        let is_active = self.active_model_id.as_deref() == Some(model_id);
        let base_ctx = if is_active {
            self.active_params().context_length
        } else {
            GenerationParams::default().context_length
        };
        let kv_quant = if is_active {
            self.active_params().kv_cache_quant
        } else {
            KvCacheQuant::F16
        };
        let context_length = metadata.map_or(base_ctx, |m| base_ctx.min(m.context_length.max(1)));
        let mmproj_bytes = model
            .filter(|m| {
                m.is_vision_capable() && (!is_active || self.active_params().vision_enabled)
            })
            .and_then(|m| self.mmproj_sizes.get(&m.id).copied())
            .unwrap_or(0);
        let fallback_layers = self
            .offload_plans
            .get(model_id)
            .map_or(0, |p| p.total_layers);
        let plan = estimate_manual_offload_with_options(
            metadata,
            self.hardware.as_ref(),
            ManualOffloadOptions {
                context_length,
                fallback_total_layers: fallback_layers,
                requested_layers: n_gpu_layers,
                mmproj_bytes,
                kv_cache_quant: kv_quant,
            },
        );
        self.offload_plans.insert(model_id.to_owned(), plan);
    }

    pub fn active_model_vram_estimate(&self) -> Option<(OffloadPlan, u64)> {
        let model = self.active_model()?;
        let gguf = model.gguf.as_ref()?;
        let params = self.active_params();
        let ctx = params.context_length.min(gguf.context_length.max(1));
        let total_layers = gguf.block_count.saturating_add(1);
        let requested_layers = self
            .offload_plans
            .get(&model.id)
            .map_or(total_layers, |p| p.n_gpu_layers);
        let mmproj_bytes = if model.is_vision_capable() && params.vision_enabled {
            self.mmproj_sizes.get(&model.id).copied().unwrap_or(0)
        } else {
            0
        };
        let plan = estimate_manual_offload_with_options(
            Some(gguf),
            self.hardware.as_ref(),
            ManualOffloadOptions {
                context_length: ctx,
                fallback_total_layers: total_layers,
                requested_layers,
                mmproj_bytes,
                kv_cache_quant: params.kv_cache_quant,
            },
        );
        let f16_kv = estimate_kv_cache_total_bytes(gguf, ctx, KvCacheQuant::F16);
        let active_kv = estimate_kv_cache_total_bytes(gguf, ctx, params.kv_cache_quant);
        let savings = if requested_layers == 0 {
            0
        } else {
            f16_kv.saturating_sub(active_kv)
        };
        Some((plan, savings))
    }

    pub(crate) fn select_remote_backend(&mut self, opt: RemoteBackendOption) {
        self.remote_backend_input = opt;
        match opt.0 {
            BackendKind::Ollama => {
                self.remote_url_input.clone_from(&self.settings.ollama_url);
                self.remote_api_key_input.clear();
            }
            BackendKind::OpenAiCompatible => {
                self.remote_url_input.clone_from(&self.settings.openai_url);
                self.remote_api_key_input =
                    self.settings.openai_api_key.clone().unwrap_or_default();
            }
            BackendKind::LlamaServerLocal => {}
        }
    }

    pub(crate) fn save_remote_endpoint(&mut self) {
        let base_url = self.remote_url_input.trim().to_owned();
        if base_url.is_empty() {
            self.show_error("Endpoint base URL must not be empty.");
            return;
        }
        let api_key = {
            let k = self.remote_api_key_input.trim();
            (!k.is_empty()).then(|| k.to_owned())
        };
        let explicit_model_id = {
            let m = self.remote_model_id_input.trim();
            (!m.is_empty()).then(|| m.to_owned())
        };
        self.clear_toast();
        self.remote_model_id_input.clear();
        let supports_vision = self.studio.remote_supports_vision;
        self.studio.remote_supports_vision = false;
        self.dispatch(CoordinatorCommand::SaveRemoteEndpoint {
            backend: self.remote_backend_input.0,
            base_url,
            api_key,
            explicit_model_id,
            supports_vision,
        });
    }

    pub(crate) fn remove_model(&mut self, model_id: String) {
        let deleted_location = self
            .models
            .iter()
            .find(|m| m.id == model_id)
            .map(|m| m.location.clone());
        self.models.retain(|m| m.id != model_id);
        self.hub
            .clear_completed_download_for_model(&model_id, deleted_location.as_deref());
        self.offload_plans.remove(&model_id);
        self.mmproj_sizes.remove(&model_id);
        if self.layout.ejected_model_id.as_deref() == Some(model_id.as_str()) {
            self.layout.ejected_model_id = None;
        }
        if self.settings.last_used_model_id.as_deref() == Some(model_id.as_str()) {
            self.settings.last_used_model_id = None;
        }
        if self.active_model_id.as_deref() == Some(model_id.as_str()) {
            self.active_model_id = None;
            self.settings.active_model_id = None;
            self.dispatch(CoordinatorCommand::Core(AppCommand::UnloadModel));
        }
        self.dispatch(CoordinatorCommand::DeleteModel { model_id });
    }

    pub(crate) fn apply_models_updated(
        &mut self,
        models: Vec<ModelDescriptor>,
        offload_plans: Vec<(String, OffloadPlan)>,
        mmproj_sizes: Vec<(String, u64)>,
        notice: Option<String>,
    ) {
        self.models = models;
        for (id, plan) in offload_plans {
            self.offload_plans.insert(id, plan);
        }
        self.mmproj_sizes = mmproj_sizes.into_iter().collect();
        let active_missing = self
            .active_model_id
            .as_deref()
            .is_some_and(|id| !self.models.iter().any(|m| m.id == id));
        if active_missing {
            self.active_model_id = None;
            self.settings.active_model_id = None;
        }
        if let Some(active) = self.active_model().cloned()
            && !active.is_vision_capable()
        {
            self.mutate_active_params(|p| p.vision_enabled = false);
        }
        if let Some(msg) = notice {
            self.show_notice(msg);
        }
    }

    pub(crate) fn apply_registered_model(
        &mut self,
        model: ModelDescriptor,
        offload_plan: Option<OffloadPlan>,
        mmproj_size_bytes: u64,
        notice: String,
    ) {
        if let Some(plan) = offload_plan {
            self.offload_plans.insert(model.id.clone(), plan);
        }
        if mmproj_size_bytes > 0 {
            self.mmproj_sizes
                .insert(model.id.clone(), mmproj_size_bytes);
        } else {
            self.mmproj_sizes.remove(&model.id);
        }
        if let Some(existing) = self.models.iter_mut().find(|m| m.id == model.id) {
            *existing = model.clone();
        } else {
            self.models.push(model.clone());
            self.models
                .sort_by(|a, b| a.display_name.cmp(&b.display_name));
        }
        if self.settings.last_used_model_id.is_none() {
            self.settings.last_used_model_id = Some(model.id);
        }
        self.gguf_path_input.clear();
        self.studio.gguf_mmproj_input.clear();
        self.gguf_name_input.clear();
        self.show_notice(notice);
    }

    pub(crate) fn handle_model_ui_message(&mut self, message: UiMessage) -> bool {
        match message {
            UiMessage::OpenFilePicker(target) => self.open_file_picker(target),
            UiMessage::GgufPathInputChanged(v) => self.gguf_path_input = v,
            UiMessage::GgufMmprojInputChanged(v) => self.studio.gguf_mmproj_input = v,
            UiMessage::GgufNameInputChanged(v) => self.gguf_name_input = v,
            UiMessage::GgufReasoningToggled(v) => self.gguf_supports_reasoning = v,
            UiMessage::RegisterGgufModel => self.register_gguf_model(),
            UiMessage::ModelGpuLayersChanged {
                model_id,
                n_gpu_layers,
            } => self.update_offload_layers(&model_id, n_gpu_layers),
            UiMessage::CommitModelGpuLayers(model_id) => {
                if let Some(plan) = self.offload_plans.get(&model_id).copied() {
                    self.dispatch(CoordinatorCommand::SaveOffloadPlan { model_id, plan });
                }
            }
            UiMessage::LlamaBinaryInputChanged(v) => self.llama_binary_input = v,
            UiMessage::SaveLlamaBinaryPath => {
                let trimmed = self.llama_binary_input.trim().to_owned();
                self.settings.llama_binary_path.clone_from(&trimmed);
                self.dispatch(CoordinatorCommand::SaveLlamaBinaryPath {
                    binary_path: trimmed,
                });
            }
            UiMessage::RemoteBackendSelected(opt) => self.select_remote_backend(opt),
            UiMessage::RemoteUrlInputChanged(v) => self.remote_url_input = v,
            UiMessage::RemoteApiKeyInputChanged(v) => self.remote_api_key_input = v,
            UiMessage::RemoteModelIdInputChanged(v) => self.remote_model_id_input = v,
            UiMessage::RemoteVisionToggled(v) => self.studio.remote_supports_vision = v,
            UiMessage::SaveRemoteEndpoint => self.save_remote_endpoint(),
            UiMessage::RefreshBackendModels(kind) => {
                self.dispatch(CoordinatorCommand::Core(AppCommand::RefreshModels {
                    backend: kind,
                }));
            }
            UiMessage::UseModelInChat(model_id) => {
                self.apply_active_model(model_id);
                self.switch_view(ActiveView::Chat);
            }
            UiMessage::DeleteModel(model_id) => {
                self.pending_confirm = None;
                self.remove_model(model_id);
            }
            other => return self.handle_capability_or_lifecycle_message(other),
        }
        true
    }
}
