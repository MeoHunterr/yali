use std::collections::HashMap;

use iced::widget::text_editor;
use yali_core::{
    AppCommand, ContextLevel, ContextMeter, GenerationParams, MessageId, PendingAttachment,
    SamplingProfile, SystemPromptPreset, estimate_context_meter, estimate_text_tokens,
    inline_doc_token_budget, retrieval_doc_token_budget,
};

use crate::message::{CoordinatorCommand, PromptPresetChoice, SamplingChoice, UiMessage};
use crate::state::AppState;

const MESSAGE_FRAME_OVERHEAD_TOKENS: u32 = 4;

#[derive(Debug)]
pub struct StudioUxState {
    pub prompt_presets: Vec<SystemPromptPreset>,
    pub sampling_profiles: Vec<SamplingProfile>,
    pub default_params: GenerationParams,
    pub system_prompt_content: text_editor::Content,
    pub preset_name_input: String,
    pub profile_name_input: String,
    pub max_tokens_input: String,
    pub ctx_size_input: String,
    pub seed_input: String,
    pub pending_attachments: Vec<PendingAttachment>,
    pub editing_message_id: Option<MessageId>,
    pub edit_draft_content: text_editor::Content,
    pub last_copied_message_id: Option<MessageId>,
    pub copy_code_seq: u64,
    pub branch_memory: HashMap<MessageId, MessageId>,
    pub gguf_mmproj_input: String,
    pub remote_supports_vision: bool,
}

impl Default for StudioUxState {
    fn default() -> Self {
        let default_params = GenerationParams::default();
        let mut s = Self {
            prompt_presets: SystemPromptPreset::builtin_presets(),
            sampling_profiles: SamplingProfile::builtin_profiles(),
            system_prompt_content: text_editor::Content::new(),
            preset_name_input: String::new(),
            profile_name_input: String::new(),
            max_tokens_input: String::new(),
            ctx_size_input: default_params.context_length.to_string(),
            seed_input: String::new(),
            pending_attachments: Vec::new(),
            editing_message_id: None,
            edit_draft_content: text_editor::Content::new(),
            last_copied_message_id: None,
            copy_code_seq: 0,
            branch_memory: HashMap::new(),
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
        self.set_system_prompt(params.system_prompt.as_deref().unwrap_or(""));
        self.max_tokens_input = params
            .max_tokens
            .map_or_else(String::new, |v| v.to_string());
        self.ctx_size_input = params.context_length.to_string();
        self.seed_input = params.seed.map_or_else(String::new, |v| v.to_string());
    }

    pub fn set_system_prompt(&mut self, text: &str) {
        self.system_prompt_content = text_editor::Content::with_text(text);
    }

    pub fn system_prompt_text(&self) -> String {
        self.system_prompt_content.text()
    }

    pub fn set_edit_draft(&mut self, text: &str) {
        self.edit_draft_content = text_editor::Content::with_text(text);
    }

    pub fn edit_draft_text(&self) -> String {
        self.edit_draft_content.text()
    }

    pub fn clear_edit_draft(&mut self) {
        self.editing_message_id = None;
        self.edit_draft_content = text_editor::Content::new();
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
        let history: Vec<yali_core::ChatMessage> = self
            .active_conversation()
            .map(|c| c.active_branch().into_iter().cloned().collect())
            .unwrap_or_default();
        let mut meter = estimate_context_meter(params, &history, "", &[]);
        let mut doc_tokens: u32 = 0;
        let mut image_tokens: u32 = 0;
        for att in &self.studio.pending_attachments {
            match att {
                PendingAttachment::Text(file) => {
                    doc_tokens = doc_tokens
                        .saturating_add(8)
                        .saturating_add(estimate_text_tokens(&file.filename))
                        .saturating_add(estimate_text_tokens(&file.content));
                }
                PendingAttachment::Image(_) => {
                    image_tokens = image_tokens.saturating_add(768);
                }
            }
        }
        let effective_doc_tokens = if doc_tokens > inline_doc_token_budget(params.context_length) {
            retrieval_doc_token_budget(params.context_length)
        } else {
            doc_tokens
        };
        let has_payload = self.composer_has_text || !self.studio.pending_attachments.is_empty();
        if has_payload {
            let extra = MESSAGE_FRAME_OVERHEAD_TOKENS
                .saturating_add(self.composer_draft_tokens)
                .saturating_add(effective_doc_tokens)
                .saturating_add(image_tokens);
            meter.estimated_tokens = meter.estimated_tokens.saturating_add(extra);
        }
        meter.usage_ratio = (meter.estimated_tokens as f32) / (meter.ctx_size as f32);
        meter.level = if meter.usage_ratio >= 0.90 {
            ContextLevel::Critical
        } else if meter.usage_ratio >= 0.70 {
            ContextLevel::Warning
        } else {
            ContextLevel::Normal
        };
        meter
    }

    pub(crate) fn update_active_params_live(&mut self, f: impl FnOnce(&mut GenerationParams)) {
        let mut next = self.active_params().clone();
        f(&mut next);
        if next.validate().is_err() {
            return;
        }
        self.studio.default_params = next.clone();
        if let Some(conv_id) = self.active_conversation_id.as_ref()
            && let Some(conv) = self.conversations.iter_mut().find(|c| &c.id == conv_id)
        {
            conv.params = next;
        }
    }

    pub(crate) fn commit_active_params(&self) {
        let params = self.active_params().clone();
        if let Some(conv_id) = self.active_conversation_id.clone() {
            self.dispatch(CoordinatorCommand::Core(
                AppCommand::UpdateGenerationParams {
                    conversation_id: conv_id,
                    params,
                },
            ));
        } else {
            self.dispatch(CoordinatorCommand::SyncVramSaver {
                flash_attention: params.flash_attention,
                kv_cache_quant: params.kv_cache_quant,
                ctx_size: params.context_length,
            });
        }
    }

    pub(crate) fn mutate_active_params(&mut self, f: impl FnOnce(&mut GenerationParams)) {
        self.update_active_params_live(f);
        self.commit_active_params();
    }

    pub(crate) fn handle_studio_ux_message(&mut self, msg: UiMessage) -> bool {
        match msg {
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
                self.studio
                    .set_system_prompt(next_prompt.as_deref().unwrap_or(""));
                self.mutate_active_params(|params| params.system_prompt = next_prompt);
            }
            UiMessage::SystemPromptAction(action) => {
                let is_edit = matches!(action, text_editor::Action::Edit(_));
                self.studio.system_prompt_content.perform(action);
                if is_edit {
                    let text = self.studio.system_prompt_text();
                    let normalized = (!text.trim().is_empty()).then_some(text);
                    self.mutate_active_params(|params| params.system_prompt = normalized);
                }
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
}
