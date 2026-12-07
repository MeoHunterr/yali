use std::time::{Duration, Instant};

use yali_core::{AppCommand, BackendKind, FitVerdict, KvCacheQuant, ModelDescriptor, OffloadPlan};
use yali_hardware::{
    ManualOffloadOptions, estimate_kv_cache_total_bytes, estimate_manual_offload_with_options,
};

use crate::layout_state::LoadingModelState;
use crate::message::{CoordinatorCommand, UiMessage};
use crate::settings_types::MemoryGuardrailMode;
use crate::state::AppState;
use crate::studio_sampling::{MIN_CTX_SIZE, clamp_ctx_size};

const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(450);

#[derive(Debug, Clone)]
pub struct PreloadDraft {
    pub model_id: String,
    pub ctx_size: u32,
    pub n_gpu_layers: u32,
    pub total_layers: u32,
    pub kv_cache_quant: KvCacheQuant,
    pub flash_attention: bool,
    pub selected_at: Instant,
}

#[derive(Debug, Default, Clone)]
pub struct PreloadState {
    pub draft: Option<PreloadDraft>,
}

impl PreloadState {
    pub fn clear(&mut self) {
        self.draft = None;
    }
}

impl AppState {
    pub fn preload_model(&self) -> Option<&ModelDescriptor> {
        let id = self.preload.draft.as_ref()?.model_id.as_str();
        self.models.iter().find(|m| m.id == id)
    }

    pub fn preload_vram_estimate(&self) -> Option<(OffloadPlan, u64)> {
        let draft = self.preload.draft.as_ref()?;
        let model = self.models.iter().find(|m| m.id == draft.model_id)?;
        let gguf = model.gguf.as_ref()?;
        let ctx = draft.ctx_size.min(gguf.context_length.max(1));
        let mmproj_bytes = if model.is_vision_capable() {
            self.mmproj_sizes.get(&model.id).copied().unwrap_or(0)
        } else {
            0
        };
        let plan = estimate_manual_offload_with_options(
            Some(gguf),
            self.hardware.as_ref(),
            ManualOffloadOptions {
                context_length: ctx,
                fallback_total_layers: draft.total_layers,
                requested_layers: draft.n_gpu_layers,
                mmproj_bytes,
                kv_cache_quant: draft.kv_cache_quant,
            },
        );
        let f16_kv = estimate_kv_cache_total_bytes(gguf, ctx, KvCacheQuant::F16);
        let active_kv = estimate_kv_cache_total_bytes(gguf, ctx, draft.kv_cache_quant);
        let savings = if draft.n_gpu_layers == 0 {
            0
        } else {
            f16_kv.saturating_sub(active_kv)
        };
        Some((plan, savings))
    }

    pub(crate) fn handle_preload_message(&mut self, msg: UiMessage) -> bool {
        match msg {
            UiMessage::SelectPreloadModel(model_id) => self.select_preload_model(model_id),
            UiMessage::QuickLoadModel(model_id) => {
                self.preload.clear();
                self.apply_active_model(model_id);
            }
            UiMessage::PreloadCtxSelected(ctx) => {
                let max_ctx = self
                    .preload_model()
                    .and_then(|m| m.gguf.as_ref())
                    .map(|g| g.context_length);
                if let Some(draft) = self.preload.draft.as_mut() {
                    draft.ctx_size = clamp_ctx_size(ctx, max_ctx);
                }
            }
            UiMessage::PreloadGpuLayersChanged(layers) => {
                if let Some(draft) = self.preload.draft.as_mut() {
                    draft.n_gpu_layers = layers.min(draft.total_layers);
                }
            }
            UiMessage::PreloadFlashAttentionToggled(enabled) => {
                if let Some(draft) = self.preload.draft.as_mut() {
                    draft.flash_attention = enabled;
                    if !enabled && draft.kv_cache_quant.requires_flash_attention() {
                        draft.kv_cache_quant = KvCacheQuant::F16;
                    }
                }
            }
            UiMessage::PreloadKvCacheSelected(quant) => {
                if let Some(draft) = self.preload.draft.as_mut() {
                    draft.kv_cache_quant = quant;
                    if quant.requires_flash_attention() {
                        draft.flash_attention = true;
                    }
                }
            }
            UiMessage::ConfirmPreloadModel => self.confirm_preload_model(),
            _ => return false,
        }
        true
    }

    fn select_preload_model(&mut self, model_id: String) {
        let Some(model) = self.models.iter().find(|m| m.id == model_id).cloned() else {
            return;
        };
        if model.backend != BackendKind::LlamaServerLocal
            || model.gguf.is_none()
            || !self.settings.always_show_preload_panel
        {
            self.preload.clear();
            self.apply_active_model(model_id);
            return;
        }
        let now = Instant::now();
        if let Some(existing) = &self.preload.draft
            && existing.model_id == model_id
            && now.saturating_duration_since(existing.selected_at) <= DOUBLE_CLICK_WINDOW
        {
            self.confirm_preload_model();
            return;
        }
        let Some(gguf) = model.gguf.as_ref() else {
            return;
        };
        let params = self.active_params();
        let total_layers = gguf.block_count.saturating_add(1);
        let n_gpu_layers = self
            .offload_plans
            .get(&model.id)
            .map_or(total_layers, |p| p.n_gpu_layers.min(total_layers));
        let max_ctx = gguf.context_length.max(MIN_CTX_SIZE);
        let ctx_size = self
            .settings
            .resolve_context_length_for(Some(&model), self.hardware.as_ref())
            .clamp(MIN_CTX_SIZE, max_ctx);
        self.preload.draft = Some(PreloadDraft {
            model_id,
            ctx_size,
            n_gpu_layers,
            total_layers,
            kv_cache_quant: params.kv_cache_quant,
            flash_attention: params.effective_flash_attention(),
            selected_at: now,
        });
    }

    pub(crate) fn confirm_preload_model(&mut self) {
        let Some(draft) = self.preload.draft.clone() else {
            return;
        };
        let Some(model) = self.models.iter().find(|m| m.id == draft.model_id).cloned() else {
            self.preload.clear();
            return;
        };
        let computed_plan = self.preload_vram_estimate().map(|(plan, _)| plan);
        if let Some(plan) = computed_plan {
            self.offload_plans.insert(model.id.clone(), plan);
            self.dispatch(CoordinatorCommand::SaveOffloadPlan {
                model_id: model.id.clone(),
                plan,
            });
        }
        let effective_fa = draft.flash_attention || draft.kv_cache_quant.requires_flash_attention();
        self.studio.ctx_size_input = draft.ctx_size.to_string();
        self.update_active_params_live(|p| {
            p.context_length = draft.ctx_size;
            p.flash_attention = effective_fa;
            p.kv_cache_quant = draft.kv_cache_quant;
        });
        self.preload.clear();
        self.apply_active_model(model.id);
    }

    pub(crate) fn dispatch_local_model_load(&mut self, model: &ModelDescriptor) {
        if model.backend != BackendKind::LlamaServerLocal || !self.server.engine_configured {
            return;
        }
        let params = self.active_params().clone();
        let ctx_size = model
            .gguf
            .as_ref()
            .map_or(params.context_length, |g| {
                params.context_length.min(g.context_length.max(1))
            })
            .max(1);
        let offload_plan = self.offload_plans.get(&model.id).copied();
        if !self.check_memory_guardrail(model, offload_plan) {
            return;
        }
        let vision_enabled = params.vision_enabled && model.is_vision_capable();
        let load_seq = self.allocate_request_seq();
        self.layout.loading_model = Some(LoadingModelState {
            model_id: model.id.clone(),
            display_name: model.display_name.clone(),
            load_seq,
            pulse_phase: 0,
        });
        self.dispatch(CoordinatorCommand::LoadLocalModel {
            model_id: model.id.clone(),
            ctx_size,
            offload_plan,
            flash_attention: params.effective_flash_attention(),
            kv_cache_quant: params.kv_cache_quant,
            vision_enabled,
            load_seq,
        });
    }

    fn check_memory_guardrail(
        &mut self,
        model: &ModelDescriptor,
        offload_plan: Option<OffloadPlan>,
    ) -> bool {
        let (Some(hw), Some(gguf)) = (self.hardware.as_ref(), model.gguf.as_ref()) else {
            return true;
        };
        match self.settings.memory_guardrail {
            MemoryGuardrailMode::Relaxed => true,
            MemoryGuardrailMode::Strict => {
                let verdict = FitVerdict::evaluate(hw, gguf.file_size_bytes, offload_plan.as_ref());
                if verdict == FitVerdict::LikelyTooLarge {
                    self.show_error(format!(
                        "Blocked by Strict memory guardrail: '{}' exceeds available VRAM + system RAM.",
                        model.display_name
                    ));
                    return false;
                }
                true
            }
            MemoryGuardrailMode::Balanced => {
                if !hw.gpus.is_empty()
                    && let Some(plan) = offload_plan
                    && plan.total_layers > 0
                    && plan.n_gpu_layers.saturating_mul(2) < plan.total_layers
                {
                    self.show_notice(format!(
                        "Memory guardrail: '{}' spills heavily to system RAM ({}/{} GPU layers).",
                        model.display_name, plan.n_gpu_layers, plan.total_layers
                    ));
                }
                true
            }
        }
    }

    pub(crate) fn handle_model_load_finished(
        &mut self,
        display_name: String,
        load_seq: u64,
        error: Option<String>,
    ) {
        let is_current = self
            .layout
            .loading_model
            .as_ref()
            .is_some_and(|m| m.load_seq == load_seq);
        if is_current {
            self.layout.loading_model = None;
        }
        if let Some(err) = error {
            self.show_error(format!("Failed to load {display_name}: {err}"));
        } else if is_current {
            self.show_notice(format!("Loaded {display_name}"));
            self.dispatch(CoordinatorCommand::Core(AppCommand::ProbeHardware));
        }
    }
}
