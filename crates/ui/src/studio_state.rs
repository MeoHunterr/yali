use yali_core::{
    AppCommand, ContextMeter, GenerationParams, MessageId, PendingAttachment, SamplingProfile,
    SystemPromptPreset, estimate_context_meter,
};

use crate::message::{CoordinatorCommand, PromptPresetChoice, SamplingChoice, UiMessage};
use crate::state::{AppState, now_unix_ms};

#[derive(Debug, Clone)]
pub struct StudioUxState {
    pub attach_bar_open: bool,
    pub prompt_presets: Vec<SystemPromptPreset>,
    pub sampling_profiles: Vec<SamplingProfile>,
    pub default_params: GenerationParams,
    pub system_prompt_input: String,
    pub preset_name_input: String,
    pub profile_name_input: String,
    pub max_tokens_input: String,
    pub ctx_size_input: String,
    pub seed_input: String,
    pub attach_path_input: String,
    pub pending_attachments: Vec<PendingAttachment>,
    pub editing_message_id: Option<MessageId>,
    pub edit_draft_input: String,
    pub last_copied_message_id: Option<MessageId>,
    pub gguf_mmproj_input: String,
    pub remote_supports_vision: bool,
}

impl Default for StudioUxState {
    fn default() -> Self {
        let default_params = GenerationParams::default();
        let mut s = Self {
            attach_bar_open: false,
            prompt_presets: SystemPromptPreset::builtin_presets(),
            sampling_profiles: SamplingProfile::builtin_profiles(),
            system_prompt_input: String::new(),
            preset_name_input: String::new(),
            profile_name_input: String::new(),
            max_tokens_input: String::new(),
            ctx_size_input: default_params.context_length.to_string(),
            seed_input: String::new(),
            attach_path_input: String::new(),
            pending_attachments: Vec::new(),
            editing_message_id: None,
            edit_draft_input: String::new(),
            last_copied_message_id: None,
            gguf_mmproj_input: String::new(),
            remote_supports_vision: false,
            default_params,
        };
        let snap = s.default_params.clone();
        s.sync_inputs_from_params(&snap);
        s
    }
}

impl StudioUxState {
    pub fn sync_inputs_from_params(&mut self, params: &GenerationParams) {
        self.system_prompt_input = params.system_prompt.clone().unwrap_or_default();
        self.max_tokens_input = params
            .max_tokens
            .map_or_else(String::new, |v| v.to_string());
        self.ctx_size_input = params.context_length.to_string();
        self.seed_input = params.seed.map_or_else(String::new, |v| v.to_string());
    }
}

impl AppState {
    pub fn active_params(&self) -> &GenerationParams {
        self.active_conversation()
            .map_or(&self.studio.default_params, |c| &c.params)
    }

    pub fn active_model_supports_vision(&self) -> bool {
        let Some(active_id) = self.active_model_id.as_deref() else {
            return false;
        };
        self.models
            .iter()
            .find(|m| m.id == active_id)
            .is_some_and(yali_core::ModelDescriptor::is_vision_capable)
    }

    pub fn active_vision_enabled(&self) -> bool {
        self.active_model_supports_vision() && self.active_params().vision_enabled
    }

    pub(crate) fn check_vision_attachment_allowed(&mut self) -> bool {
        if !self.active_model_supports_vision() {
            self.show_error(
                "Active model does not support Vision attachments (requires companion mmproj or Vision-capable endpoint).",
            );
            return false;
        }
        if !self.active_params().vision_enabled {
            self.show_error(
                "Vision is turned OFF — enable the Vision toggle chip to attach images.",
            );
            return false;
        }
        true
    }

    pub fn sampling_choices(&self) -> Vec<SamplingChoice> {
        let mut out: Vec<SamplingChoice> = self
            .studio
            .sampling_profiles
            .iter()
            .cloned()
            .map(SamplingChoice::Profile)
            .collect();
        out.push(SamplingChoice::Custom);
        out
    }

    pub fn selected_sampling_choice(&self) -> SamplingChoice {
        let params = self.active_params();
        self.studio
            .sampling_profiles
            .iter()
            .find(|p| p.matches_params(params))
            .cloned()
            .map_or(SamplingChoice::Custom, SamplingChoice::Profile)
    }

    pub fn prompt_preset_choices(&self) -> Vec<PromptPresetChoice> {
        let mut out = vec![PromptPresetChoice::None];
        out.extend(
            self.studio
                .prompt_presets
                .iter()
                .cloned()
                .map(PromptPresetChoice::Preset),
        );
        out
    }

    pub fn selected_prompt_preset_choice(&self) -> PromptPresetChoice {
        let current = self.active_params().system_prompt.as_deref().unwrap_or("");
        if current.trim().is_empty() {
            return PromptPresetChoice::None;
        }
        self.studio
            .prompt_presets
            .iter()
            .find(|p| p.content.trim() == current.trim())
            .cloned()
            .map_or(PromptPresetChoice::None, PromptPresetChoice::Preset)
    }

    pub fn context_meter(&self) -> ContextMeter {
        let params = self.active_params();
        let history = self
            .active_conversation()
            .map_or(&[][..], |c| c.messages.as_slice());
        let draft = self.composer_content.text();
        estimate_context_meter(params, history, &draft, &self.studio.pending_attachments)
    }

    pub(crate) fn mutate_active_params(&mut self, f: impl FnOnce(&mut GenerationParams)) {
        let mut next = self.active_params().clone();
        f(&mut next);
        if next.validate().is_err() {
            return;
        }
        self.studio.default_params = next.clone();
        if let Some(conv_id) = self.active_conversation_id.clone() {
            if let Some(conv) = self.conversations.iter_mut().find(|c| c.id == conv_id) {
                conv.params = next.clone();
            }
            self.dispatch(CoordinatorCommand::Core(
                AppCommand::UpdateGenerationParams {
                    conversation_id: conv_id,
                    params: next,
                },
            ));
        }
    }

    pub(crate) fn handle_studio_ux_message(&mut self, msg: UiMessage) -> bool {
        match msg {
            UiMessage::ToggleAttachBar => {
                self.studio.attach_bar_open = !self.studio.attach_bar_open;
            }
            UiMessage::AttachPathChanged(v) => self.studio.attach_path_input = v,
            UiMessage::RequestAttachFile => self.request_attach_file(),
            UiMessage::RemoveAttachment(idx) => {
                if idx < self.studio.pending_attachments.len() {
                    self.studio.pending_attachments.remove(idx);
                }
            }
            UiMessage::SelectPromptPreset(choice) => {
                let next_prompt = match choice {
                    PromptPresetChoice::None => None,
                    PromptPresetChoice::Preset(p) => Some(p.content),
                };
                self.studio.system_prompt_input = next_prompt.clone().unwrap_or_default();
                self.mutate_active_params(|params| params.system_prompt = next_prompt);
            }
            UiMessage::SystemPromptChanged(text) => {
                self.studio.system_prompt_input.clone_from(&text);
                let normalized = (!text.trim().is_empty()).then_some(text);
                self.mutate_active_params(|params| params.system_prompt = normalized);
            }
            UiMessage::PresetNameChanged(v) => self.studio.preset_name_input = v,
            UiMessage::SavePromptPreset => self.save_prompt_preset(),
            UiMessage::DeletePromptPreset(id) => {
                self.studio
                    .prompt_presets
                    .retain(|p| p.id != id || p.is_builtin);
                self.dispatch(CoordinatorCommand::DeletePromptPreset(id));
            }
            other => return self.handle_sampling_message(other),
        }
        true
    }

    fn handle_sampling_message(&mut self, msg: UiMessage) -> bool {
        match msg {
            UiMessage::SelectSamplingChoice(choice) => {
                if let SamplingChoice::Profile(profile) = choice {
                    self.mutate_active_params(|params| profile.apply_to(params));
                    let synced = self.active_params().clone();
                    self.studio.sync_inputs_from_params(&synced);
                }
            }
            UiMessage::TemperatureChanged(v) => {
                self.mutate_active_params(|p| p.temperature = (v * 100.0).round() / 100.0);
            }
            UiMessage::TopPChanged(v) => {
                self.mutate_active_params(|p| p.top_p = (v * 100.0).round() / 100.0);
            }
            UiMessage::MinPChanged(v) => {
                self.mutate_active_params(|p| p.min_p = (v * 100.0).round() / 100.0);
            }
            UiMessage::RepeatPenaltyChanged(v) => {
                self.mutate_active_params(|p| p.repeat_penalty = (v * 100.0).round() / 100.0);
            }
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

    fn apply_ctx_size_input(&mut self, raw: String) {
        let trimmed = raw.trim();
        if trimmed.chars().all(|c| c.is_ascii_digit()) {
            self.studio.ctx_size_input.clone_from(&raw);
            if let Ok(val) = trimmed.parse::<u32>()
                && (256..=yali_core::MAX_CONTEXT_LENGTH).contains(&val)
            {
                self.mutate_active_params(|p| p.context_length = val);
            }
        }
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

    fn request_attach_file(&mut self) {
        if self.studio.pending_attachments.len() >= yali_core::MAX_ATTACHMENTS_PER_TURN {
            self.show_error(format!(
                "Maximum {} attachments per turn reached.",
                yali_core::MAX_ATTACHMENTS_PER_TURN
            ));
            return;
        }
        let path = self.studio.attach_path_input.trim().to_owned();
        if path.is_empty() {
            self.show_error("Enter a file or image path to attach to the prompt.");
            return;
        }
        if yali_core::infer_image_mime_type(&path).is_some()
            && !self.check_vision_attachment_allowed()
        {
            return;
        }
        self.clear_toast();
        self.dispatch(CoordinatorCommand::LoadAttachment { path });
    }

    fn save_prompt_preset(&mut self) {
        let name = self.studio.preset_name_input.trim().to_owned();
        let content = self.studio.system_prompt_input.trim().to_owned();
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

    fn save_sampling_profile(&mut self) {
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
