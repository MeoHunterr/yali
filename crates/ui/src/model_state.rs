use yali_core::{AppCommand, BackendKind};
use yali_hardware::estimate_manual_offload;

use crate::message::{CoordinatorCommand, RemoteBackendOption};
use crate::state::AppState;

impl AppState {
    pub(crate) fn apply_active_model(&mut self, model_id: String) {
        if !self.models.iter().any(|m| m.id == model_id) {
            return;
        }
        self.active_model_id = Some(model_id.clone());
        self.settings.active_model_id = Some(model_id.clone());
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
            self.error_banner = Some("Enter a local .gguf file path.".to_owned());
            return;
        }
        let display_name = {
            let trimmed = self.gguf_name_input.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        };
        let context_length = self
            .active_conversation()
            .map_or(4096, |c| c.params.context_length);
        self.error_banner = None;
        self.dispatch(CoordinatorCommand::RegisterGguf {
            path,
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
            self.error_banner = Some("Endpoint base URL must not be empty.".to_owned());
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
        self.error_banner = None;
        self.remote_model_id_input.clear();
        self.dispatch(CoordinatorCommand::SaveRemoteEndpoint {
            backend: self.remote_backend_input.0,
            base_url,
            api_key,
            explicit_model_id,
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
}
