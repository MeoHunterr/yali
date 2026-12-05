use std::path::Path;

use yali_core::{AppCommand, BackendKind, ModelDescriptor, OffloadPlan};
use yali_hardware::estimate_manual_offload;

use crate::message::{
    ActiveView, CoordinatorCommand, FilePickerTarget, RemoteBackendOption, UiMessage,
};
use crate::state::AppState;

impl AppState {
    pub(crate) fn apply_active_model(&mut self, model_id: String) {
        if !self.models.iter().any(|m| m.id == model_id) {
            return;
        }
        self.active_model_id = Some(model_id.clone());
        self.settings.active_model_id = Some(model_id.clone());
        self.layout.ejected_model_id = None;
        self.layout.model_switcher_open = false;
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
        let metadata = self
            .models
            .iter()
            .find(|m| m.id == model_id)
            .and_then(|m| m.gguf.as_ref());
        let context_length = metadata.map_or(4096, |m| m.context_length);
        let fallback_layers = self
            .offload_plans
            .get(model_id)
            .map_or(0, |p| p.total_layers);
        let plan = estimate_manual_offload(
            metadata,
            self.hardware.as_ref(),
            context_length,
            fallback_layers,
            n_gpu_layers,
        );
        self.offload_plans.insert(model_id.to_owned(), plan);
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
        self.models.retain(|m| m.id != model_id);
        self.offload_plans.remove(&model_id);
        if self.active_model_id.as_deref() == Some(model_id.as_str()) {
            self.active_model_id = self.models.first().map(|m| m.id.clone());
            self.dispatch(CoordinatorCommand::SaveActiveModel {
                model_id: self.active_model_id.clone(),
            });
        }
        self.dispatch(CoordinatorCommand::DeleteModel { model_id });
    }

    pub(crate) fn apply_models_updated(
        &mut self,
        models: Vec<ModelDescriptor>,
        offload_plans: Vec<(String, OffloadPlan)>,
        notice: Option<String>,
    ) {
        self.models = models;
        for (id, plan) in offload_plans {
            self.offload_plans.insert(id, plan);
        }
        let active_missing = self
            .active_model_id
            .as_deref()
            .is_some_and(|id| !self.models.iter().any(|m| m.id == id));
        let idle_without_eject =
            self.active_model_id.is_none() && self.layout.ejected_model_id.is_none();
        if active_missing || idle_without_eject {
            self.active_model_id = self.models.first().map(|m| m.id.clone());
        }
        if let Some(msg) = notice {
            self.show_notice(msg);
        }
    }

    pub(crate) fn apply_registered_model(
        &mut self,
        model: ModelDescriptor,
        offload_plan: Option<OffloadPlan>,
        notice: String,
    ) {
        if let Some(plan) = offload_plan {
            self.offload_plans.insert(model.id.clone(), plan);
        }
        if let Some(existing) = self.models.iter_mut().find(|m| m.id == model.id) {
            *existing = model.clone();
        } else {
            self.models.push(model.clone());
            self.models
                .sort_by(|a, b| a.display_name.cmp(&b.display_name));
        }
        if self.active_model_id.is_none() {
            self.active_model_id = Some(model.id);
        }
        self.gguf_path_input.clear();
        self.studio.gguf_mmproj_input.clear();
        self.gguf_name_input.clear();
        self.show_notice(notice);
    }

    pub(crate) fn apply_picked_path(&mut self, target: FilePickerTarget, path: String) {
        match target {
            FilePickerTarget::GgufModel => {
                if let Some(stem) = Path::new(&path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.trim().is_empty())
                {
                    self.gguf_name_input = stem.to_owned();
                }
                self.gguf_path_input = path;
            }
            FilePickerTarget::GgufMmproj => self.studio.gguf_mmproj_input = path,
            FilePickerTarget::ModelsDirectory => self.default_models_dir_input = path,
            FilePickerTarget::LlamaBinary => self.llama_binary_input = path,
            FilePickerTarget::ChatAttachment { .. } => {
                if yali_core::infer_image_mime_type(&path).is_some()
                    && !self.active_model_supports_vision()
                {
                    self.show_error(
                        "Active model does not support Vision attachments (requires companion mmproj or Vision-capable endpoint).",
                    );
                    return;
                }
                self.clear_toast();
                self.dispatch(CoordinatorCommand::LoadAttachment { path });
            }
        }
    }

    fn open_file_picker(&mut self, target: FilePickerTarget) {
        let initial_dir = match target {
            FilePickerTarget::GgufModel => parent_dir_of(&self.gguf_path_input)
                .or_else(|| non_empty_trimmed(&self.settings.default_models_dir)),
            FilePickerTarget::GgufMmproj => parent_dir_of(&self.studio.gguf_mmproj_input)
                .or_else(|| parent_dir_of(&self.gguf_path_input))
                .or_else(|| non_empty_trimmed(&self.settings.default_models_dir)),
            FilePickerTarget::ModelsDirectory => non_empty_trimmed(&self.default_models_dir_input)
                .or_else(|| non_empty_trimmed(&self.settings.default_models_dir)),
            FilePickerTarget::LlamaBinary => parent_dir_of(&self.llama_binary_input),
            FilePickerTarget::ChatAttachment { .. } => None,
        };
        self.dispatch(CoordinatorCommand::OpenFilePicker {
            target,
            initial_dir,
        });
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
            UiMessage::DeleteModel(model_id) => self.remove_model(model_id),
            _ => return false,
        }
        true
    }
}

fn non_empty_trimmed(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn parent_dir_of(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    Path::new(trimmed)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_string_lossy().into_owned())
}
