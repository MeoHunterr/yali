use yali_core::{AppCommand, BackendKind, GgufMetadata, HardwareProfile, OffloadPlan};

use crate::message::{CoordinatorCommand, RemoteBackendOption};
use crate::state::AppState;

const OS_VRAM_HEADROOM_BYTES: u64 = 512 * 1024 * 1024;
const COMPUTE_BUFFER_BYTES: u64 = 256 * 1024 * 1024;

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
        let previous = self.offload_plans.get(model_id).copied();
        let plan = compute_manual_offload(
            metadata,
            self.hardware.as_ref(),
            context_length,
            previous,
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

pub(crate) fn compute_manual_offload(
    metadata: Option<&GgufMetadata>,
    hardware: Option<&HardwareProfile>,
    context_length: u32,
    previous: Option<OffloadPlan>,
    requested_layers: u32,
) -> OffloadPlan {
    let total_layers = metadata
        .map(|m| m.block_count)
        .or_else(|| previous.map(|p| p.total_layers))
        .unwrap_or(0);
    let n_gpu_layers = requested_layers.min(total_layers);
    let Some(meta) = metadata else {
        return OffloadPlan {
            n_gpu_layers,
            total_layers,
            estimated_vram_bytes: 0,
            fits_entirely_in_vram: false,
        };
    };

    // Match `yali_hardware::plan_offload` KV + weight layer estimation so slider adjustments stay consistent.
    let denom = 12_u128.saturating_mul(u128::from(meta.block_count)).max(1);
    let hidden_dim = (u128::from(meta.parameter_count) / denom).isqrt().max(512);
    let kv_raw = 2_u128
        .saturating_mul(hidden_dim)
        .saturating_mul(u128::from(context_length.max(1)));
    let kv_per_layer = u64::try_from(kv_raw).unwrap_or(u64::MAX);
    let weight_per_layer = meta
        .file_size_bytes
        .div_ceil(u64::from(meta.block_count.max(1)));
    let estimated_vram_bytes = match n_gpu_layers {
        0 => 0,
        n if n == total_layers => COMPUTE_BUFFER_BYTES
            .saturating_add(meta.file_size_bytes)
            .saturating_add(kv_per_layer.saturating_mul(u64::from(meta.block_count))),
        n => COMPUTE_BUFFER_BYTES.saturating_add(
            u64::from(n).saturating_mul(weight_per_layer.saturating_add(kv_per_layer)),
        ),
    };
    let usable_vram = hardware.filter(|h| !h.gpus.is_empty()).map_or(0, |h| {
        h.free_vram_bytes().saturating_sub(OS_VRAM_HEADROOM_BYTES)
    });
    OffloadPlan {
        n_gpu_layers,
        total_layers,
        estimated_vram_bytes,
        fits_entirely_in_vram: total_layers > 0
            && n_gpu_layers == total_layers
            && estimated_vram_bytes <= usable_vram,
    }
}
