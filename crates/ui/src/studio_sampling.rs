use yali_core::{KvCacheQuant, MAX_CONTEXT_LENGTH, SamplingProfile, SystemPromptPreset};

use crate::message::{CoordinatorCommand, SamplingChoice, UiMessage};
use crate::state::{AppState, now_unix_ms};

pub const MIN_CTX_SIZE: u32 = 512;
pub const CTX_SLIDER_STEP: u32 = 512;
pub const DEFAULT_CTX_CEILING: u32 = 32_768;
pub const CTX_PRESETS: [(&str, u32); 5] = [
    ("2K", 2_048),
    ("4K", 4_096),
    ("8K", 8_192),
    ("16K", 16_384),
    ("32K", 32_768),
];

pub fn effective_ctx_ceiling(model_ctx: Option<u32>, current: u32) -> u32 {
    model_ctx
        .unwrap_or(0)
        .max(DEFAULT_CTX_CEILING)
        .max(current)
        .min(MAX_CONTEXT_LENGTH)
}

pub fn clamp_ctx_size(raw: u32, model_max_ctx: Option<u32>) -> u32 {
    let ceiling = model_max_ctx
        .map_or(MAX_CONTEXT_LENGTH, |m| m.max(MIN_CTX_SIZE))
        .min(MAX_CONTEXT_LENGTH);
    raw.clamp(MIN_CTX_SIZE, ceiling)
}

pub fn snap_ctx_step(raw: u32, model_max_ctx: Option<u32>) -> u32 {
    let snapped = raw.saturating_add(CTX_SLIDER_STEP / 2) / CTX_SLIDER_STEP * CTX_SLIDER_STEP;
    clamp_ctx_size(snapped, model_max_ctx)
}

impl AppState {
    pub(crate) fn handle_sampling_message(&mut self, msg: UiMessage) -> bool {
        match msg {
            UiMessage::SelectSamplingChoice(choice) => {
                if let SamplingChoice::Profile(profile) = choice {
                    self.mutate_active_params(|params| profile.apply_to(params));
                    let synced = self.active_params().clone();
                    self.studio.sync_inputs_from_params(&synced);
                }
            }
            UiMessage::TemperatureChanged(v) => {
                self.update_active_params_live(|p| p.temperature = (v * 100.0).round() / 100.0);
            }
            UiMessage::TopPChanged(v) => {
                self.update_active_params_live(|p| p.top_p = (v * 100.0).round() / 100.0);
            }
            UiMessage::MinPChanged(v) => {
                self.update_active_params_live(|p| p.min_p = (v * 100.0).round() / 100.0);
            }
            UiMessage::RepeatPenaltyChanged(v) => {
                self.update_active_params_live(|p| {
                    p.repeat_penalty = (v * 100.0).round() / 100.0;
                });
            }
            UiMessage::CtxSizeSliderChanged(val) => {
                let snapped = snap_ctx_step(val, self.active_model_max_ctx());
                self.studio.ctx_size_input = snapped.to_string();
                self.update_active_params_live(|p| p.context_length = snapped);
            }
            UiMessage::SelectCtxSizePreset(tokens) => {
                let clamped = clamp_ctx_size(tokens, self.active_model_max_ctx());
                self.studio.ctx_size_input = clamped.to_string();
                self.mutate_active_params(|p| p.context_length = clamped);
            }
            UiMessage::CommitCtxSizeInput => self.commit_ctx_size_input(),
            UiMessage::CommitGenerationParams => self.commit_active_params(),
            UiMessage::MaxTokensInputChanged(raw) => self.apply_max_tokens_input(raw),
            UiMessage::CtxSizeInputChanged(raw) => self.apply_ctx_size_input(raw),
            UiMessage::SeedInputChanged(raw) => self.apply_seed_input(raw),
            UiMessage::ProfileNameChanged(v) => self.studio.profile_name_input = v,
            UiMessage::SaveSamplingProfile => self.save_sampling_profile(),
            UiMessage::DeleteSamplingProfile(id) => {
                self.studio
                    .sampling_profiles
                    .retain(|p| p.id != id || p.is_builtin);
                self.dispatch(CoordinatorCommand::DeleteSamplingProfile(id));
            }
            other => return self.handle_capability_toggles(other),
        }
        true
    }

    fn handle_capability_toggles(&mut self, msg: UiMessage) -> bool {
        match msg {
            UiMessage::SetThinkingEnabled(enabled) => {
                self.mutate_active_params(|p| p.thinking_enabled = enabled);
            }
            UiMessage::SetVisionEnabled(enabled) => {
                if enabled && !self.active_model_supports_vision() {
                    self.show_error(
                        "Active model has no Vision support — enable Vision or attach an mmproj in Library.",
                    );
                } else {
                    self.mutate_active_params(|p| p.vision_enabled = enabled);
                }
            }
            UiMessage::SetFlashAttention(enabled) => {
                self.mutate_active_params(|p| {
                    p.flash_attention = enabled;
                    if !enabled && p.kv_cache_quant.requires_flash_attention() {
                        p.kv_cache_quant = KvCacheQuant::F16;
                    }
                });
            }
            UiMessage::SetKvCacheQuant(quant) => {
                self.mutate_active_params(|p| {
                    p.kv_cache_quant = quant;
                    if quant.requires_flash_attention() {
                        p.flash_attention = true;
                    }
                });
            }
            _ => return false,
        }
        true
    }

    fn apply_max_tokens_input(&mut self, raw: String) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            self.studio.max_tokens_input.clear();
            self.mutate_active_params(|p| p.max_tokens = None);
        } else if let Ok(val) = trimmed.parse::<u32>()
            && val > 0
        {
            self.studio.max_tokens_input = raw;
            self.mutate_active_params(|p| p.max_tokens = Some(val));
        } else if trimmed.chars().all(|c| c.is_ascii_digit()) {
            self.studio.max_tokens_input = raw;
        }
    }

    fn active_model_max_ctx(&self) -> Option<u32> {
        self.active_model()
            .and_then(|m| m.gguf.as_ref())
            .map(|g| g.context_length)
    }

    fn apply_ctx_size_input(&mut self, raw: String) {
        let trimmed = raw.trim();
        if trimmed.chars().all(|c| c.is_ascii_digit()) {
            self.studio.ctx_size_input.clone_from(&raw);
            if let Ok(val) = trimmed.parse::<u32>()
                && (256..=MAX_CONTEXT_LENGTH).contains(&val)
            {
                self.mutate_active_params(|p| p.context_length = val);
            }
        }
    }

    fn commit_ctx_size_input(&mut self) {
        let parsed = self.studio.ctx_size_input.trim().parse::<u32>().ok();
        let next = match parsed {
            Some(val) => clamp_ctx_size(val, self.active_model_max_ctx()),
            None => self.active_params().context_length,
        };
        self.studio.ctx_size_input = next.to_string();
        self.mutate_active_params(|p| p.context_length = next);
    }

    fn apply_seed_input(&mut self, raw: String) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            self.studio.seed_input.clear();
            self.mutate_active_params(|p| p.seed = None);
        } else if let Ok(val) = trimmed.parse::<i64>()
            && val >= 0
        {
            self.studio.seed_input = raw;
            self.mutate_active_params(|p| p.seed = Some(val));
        }
    }

    pub(crate) fn save_prompt_preset(&mut self) {
        let name = self.studio.preset_name_input.trim().to_owned();
        let raw_content = self.studio.system_prompt_text();
        let content = raw_content.trim().to_owned();
        if name.is_empty() || content.is_empty() {
            self.show_error("Enter both a preset name and non-empty system prompt.");
            return;
        }
        let preset = SystemPromptPreset {
            id: self.next_unique_token("preset"),
            name,
            content,
            is_builtin: false,
            updated_at_unix_ms: now_unix_ms(),
        };
        if preset.validate().is_ok() {
            self.studio.preset_name_input.clear();
            self.studio.prompt_presets.push(preset.clone());
            self.dispatch(CoordinatorCommand::UpsertPromptPreset(preset));
        }
    }

    pub(crate) fn save_sampling_profile(&mut self) {
        let name = self.studio.profile_name_input.trim().to_owned();
        if name.is_empty() {
            self.show_error("Enter a name to save this sampling profile.");
            return;
        }
        let p = self.active_params().clone();
        let profile = SamplingProfile {
            id: self.next_unique_token("profile"),
            name,
            temperature: p.temperature,
            top_p: p.top_p,
            min_p: p.min_p,
            repeat_penalty: p.repeat_penalty,
            max_tokens: p.max_tokens,
            ctx_size: p.context_length,
            seed: p.seed,
            is_builtin: false,
            updated_at_unix_ms: now_unix_ms(),
        };
        if profile.validate().is_ok() {
            self.studio.profile_name_input.clear();
            self.studio.sampling_profiles.push(profile.clone());
            self.dispatch(CoordinatorCommand::UpsertSamplingProfile(profile));
        }
    }
}
