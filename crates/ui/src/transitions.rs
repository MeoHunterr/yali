use iced::widget::text_editor;
use yali_core::{
    AppCommand, ChatMessage, Conversation, ConversationId, GenerationParams, ImageAttachment,
    MessageId, ModelDescriptor, PendingAttachment, Role, TextAttachment,
    format_prompt_with_attachments,
};

use crate::message::{ActiveView, BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent};
use crate::state::{AppState, MessageEntry, now_unix_ms};

impl AppState {
    pub(crate) fn create_new_chat(&mut self) {
        let raw_id = self.next_unique_token("conv");
        let Ok(id) = ConversationId::new(raw_id) else {
            return;
        };
        let now = now_unix_ms();
        let params = self.studio.default_params.clone();
        let conv = Conversation {
            id: id.clone(),
            title: "New Chat".to_owned(),
            model_id: self.active_model_id.clone(),
            params: params.clone(),
            messages: Vec::new(),
            created_at_unix_ms: now,
            updated_at_unix_ms: now,
        };
        self.conversations.insert(0, conv.clone());
        self.active_conversation_id = Some(id);
        self.active_entries.clear();
        self.layout.chat_pinned_to_bottom = true;
        self.studio.editing_message_id = None;
        self.studio.sync_inputs_from_params(&params);
        self.switch_view(ActiveView::Chat);
        self.clear_toast();
        self.dispatch(CoordinatorCommand::SaveConversation(conv));
    }

    pub(crate) fn select_conversation(&mut self, id: ConversationId) {
        self.active_conversation_id = Some(id.clone());
        self.layout.chat_pinned_to_bottom = true;
        self.switch_view(ActiveView::Chat);
        self.studio.editing_message_id = None;
        if let Some(conv) = self.conversations.iter().find(|c| c.id == id) {
            if let Some(model_id) = conv.model_id.clone()
                && self.models.iter().any(|m| m.id == model_id)
            {
                self.active_model_id = Some(model_id);
            }
            let params = conv.params.clone();
            self.studio.sync_inputs_from_params(&params);
        }
        self.rebuild_active_entries();
        self.dispatch(CoordinatorCommand::Core(AppCommand::SelectConversation {
            conversation_id: id,
        }));
    }

    pub(crate) fn delete_conversation(&mut self, id: ConversationId) {
        if self
            .active_stream
            .as_ref()
            .is_some_and(|s| s.conversation_id == id)
        {
            self.cancel_active_stream();
        }
        self.conversations.retain(|c| c.id != id);
        if self.active_conversation_id.as_ref() == Some(&id) {
            self.active_conversation_id = self.conversations.first().map(|c| c.id.clone());
            if let Some(params) = self.active_conversation().map(|c| c.params.clone()) {
                self.studio.sync_inputs_from_params(&params);
            }
            self.rebuild_active_entries();
        }
        self.dispatch(CoordinatorCommand::Core(AppCommand::DeleteConversation {
            conversation_id: id,
        }));
    }

    pub(crate) fn rebuild_active_entries(&mut self) {
        let Some(active_id) = &self.active_conversation_id else {
            self.active_entries.clear();
            return;
        };
        let Some(conv) = self.conversations.iter().find(|c| &c.id == active_id) else {
            self.active_entries.clear();
            return;
        };
        let live_asst = self
            .active_stream
            .as_ref()
            .filter(|s| &s.conversation_id == active_id)
            .map(|s| (&s.assistant_message_id, s.reasoning_expanded));
        self.active_entries = conv
            .messages
            .iter()
            .cloned()
            .map(|msg| {
                let mut entry = MessageEntry::from_message(msg);
                if let Some((live_id, expanded)) = live_asst
                    && &entry.message.id == live_id
                {
                    entry.reasoning_expanded = expanded;
                }
                entry
            })
            .collect();
    }

    pub(crate) fn submit_prompt(&mut self) {
        let Some((model, final_prompt, title_seed, images)) = self.prepare_prompt_submission()
        else {
            return;
        };
        if self.active_conversation_id.is_none() {
            self.create_new_chat();
        }
        let (Some(conv_id), Ok(user_id), Ok(asst_id)) = (
            self.active_conversation_id.clone(),
            MessageId::new(self.next_unique_token("msg")),
            MessageId::new(self.next_unique_token("msg")),
        ) else {
            return;
        };
        let Some((conv_for_storage, params, messages)) = self.append_turn_messages(
            &conv_id,
            &model.id,
            &final_prompt,
            &title_seed,
            images,
            user_id,
            asst_id.clone(),
            now_unix_ms(),
        ) else {
            return;
        };
        self.composer_content = text_editor::Content::new();
        self.studio.pending_attachments.clear();
        self.studio.attach_bar_open = false;
        self.launch_turn_stream(
            conv_id,
            asst_id,
            model,
            conv_for_storage,
            messages,
            params,
            false,
        );
    }

    fn prepare_prompt_submission(
        &mut self,
    ) -> Option<(ModelDescriptor, String, String, Vec<ImageAttachment>)> {
        if self.is_streaming() {
            return None;
        }
        let raw_prompt = self.composer_content.text();
        let prompt = raw_prompt.trim();
        if prompt.is_empty() && self.studio.pending_attachments.is_empty() {
            return None;
        }
        let Some(model) = self
            .active_model_id
            .as_deref()
            .and_then(|id| self.models.iter().find(|m| m.id == id))
            .cloned()
        else {
            self.show_error("Register and select a model before sending a prompt.");
            return None;
        };
        let (text_files, images) = split_pending_attachments(&self.studio.pending_attachments);
        if !images.is_empty() && !model.is_vision_capable() {
            self.show_error(
                "Selected model does not support Vision attachments (requires companion mmproj or Vision-capable endpoint).",
            );
            return None;
        }
        let final_prompt = format_prompt_with_attachments(prompt, &text_files);
        let title_seed = if prompt.is_empty() {
            self.studio
                .pending_attachments
                .first()
                .map_or("Attachment", PendingAttachment::filename)
                .to_owned()
        } else {
            prompt.to_owned()
        };
        Some((model, final_prompt, title_seed, images))
    }

    #[allow(clippy::too_many_arguments)]
    fn append_turn_messages(
        &mut self,
        conv_id: &ConversationId,
        model_id: &str,
        prompt: &str,
        title_seed: &str,
        images: Vec<ImageAttachment>,
        user_id: MessageId,
        asst_id: MessageId,
        now: i64,
    ) -> Option<(Conversation, GenerationParams, Vec<ChatMessage>)> {
        let idx = self.conversations.iter().position(|c| &c.id == conv_id)?;
        let mut conv = self.conversations.remove(idx);
        if conv.messages.is_empty() && conv.title == "New Chat" {
            conv.title = summarize_title(title_seed);
        }
        conv.model_id = Some(model_id.to_owned());
        conv.updated_at_unix_ms = now.max(conv.created_at_unix_ms);

        let user_msg = ChatMessage {
            id: user_id,
            conversation_id: conv_id.clone(),
            role: Role::User,
            content: prompt.to_owned(),
            images,
            reasoning_content: None,
            metrics: None,
            created_at_unix_ms: conv.updated_at_unix_ms,
        };
        conv.messages.push(user_msg.clone());
        let conv_for_storage = conv.clone();
        let history = conv.messages.clone();
        let params = conv.params.clone();

        let asst_msg = ChatMessage {
            id: asst_id,
            conversation_id: conv_id.clone(),
            role: Role::Assistant,
            content: String::new(),
            images: Vec::new(),
            reasoning_content: None,
            metrics: None,
            created_at_unix_ms: conv.updated_at_unix_ms.saturating_add(1),
        };
        conv.messages.push(asst_msg.clone());
        self.conversations.insert(0, conv);

        if self.active_conversation_id.as_ref() == Some(conv_id) {
            self.active_entries
                .push(MessageEntry::from_message(user_msg));
            self.active_entries
                .push(MessageEntry::from_message(asst_msg));
        }
        Some((conv_for_storage, params, history))
    }

    pub(crate) fn cancel_active_stream(&mut self) {
        let Some(stream) = self.active_stream.take() else {
            return;
        };
        self.dispatch(CoordinatorCommand::Core(AppCommand::CancelGeneration {
            request_id: stream.request_id,
        }));
        self.finalize_aborted_assistant_message(&stream);
    }

    pub(crate) fn handle_coordinator_event(&mut self, event: CoordinatorEvent) {
        match event {
            CoordinatorEvent::Ready(tx) => self.coordinator_tx = Some(tx),
            CoordinatorEvent::Bootstrapped(snapshot) => self.apply_bootstrap(*snapshot),
            CoordinatorEvent::HardwareUpdated(profile) => {
                self.server.sync_hardware_recommendation(Some(&profile));
                self.hardware = Some(profile);
            }
            CoordinatorEvent::ModelsUpdated {
                models,
                offload_plans,
                notice,
            } => self.apply_models_updated(models, offload_plans, notice),
            CoordinatorEvent::ModelRegistered {
                model,
                offload_plan,
                notice,
            } => self.apply_registered_model(model, offload_plan, notice),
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
                self.studio.attach_path_input.clear();
                self.studio.attach_bar_open = false;
                self.studio.pending_attachments.push(att);
            }
            CoordinatorEvent::ConversationExported { path, format } => {
                self.show_notice(format!("Exported .{format} conversation to {path}"));
            }
            CoordinatorEvent::PathPicked { target, path } => self.apply_picked_path(target, path),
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
        self.hardware = snapshot.hardware;
        self.hub.downloads = snapshot.downloads;
        self.hub.hf_token_configured = snapshot.hf_token.is_some();
        self.hf_token_input = snapshot.hf_token.unwrap_or_default();
        if !snapshot.prompt_presets.is_empty() {
            self.studio.prompt_presets = snapshot.prompt_presets;
        }
        if !snapshot.sampling_profiles.is_empty() {
            self.studio.sampling_profiles = snapshot.sampling_profiles;
        }
        self.default_models_dir_input
            .clone_from(&snapshot.settings.default_models_dir);
        self.llama_binary_input
            .clone_from(&snapshot.settings.llama_binary_path);
        self.remote_url_input
            .clone_from(&snapshot.settings.ollama_url);
        self.remote_api_key_input = snapshot.settings.openai_api_key.clone().unwrap_or_default();
        self.active_model_id = snapshot
            .settings
            .active_model_id
            .clone()
            .filter(|id| self.models.iter().any(|m| &m.id == id))
            .or_else(|| self.models.first().map(|m| m.id.clone()));
        self.settings = snapshot.settings;

        if self.active_conversation_id.is_none() {
            self.active_conversation_id = self.conversations.first().map(|c| c.id.clone());
            if let Some(params) = self.active_conversation().map(|c| c.params.clone()) {
                self.studio.sync_inputs_from_params(&params);
            }
            self.rebuild_active_entries();
        }
    }
}

fn split_pending_attachments(
    pending: &[PendingAttachment],
) -> (Vec<TextAttachment>, Vec<ImageAttachment>) {
    let mut texts = Vec::new();
    let mut images = Vec::new();
    for item in pending {
        match item {
            PendingAttachment::Text(t) => texts.push(t.clone()),
            PendingAttachment::Image(i) => images.push(i.clone()),
        }
    }
    (texts, images)
}

fn summarize_title(prompt: &str) -> String {
    let first_line = prompt.lines().next().unwrap_or("New Chat").trim();
    let mut out: String = first_line.chars().take(42).collect();
    if first_line.chars().count() > 42 {
        out.push('…');
    }
    if out.is_empty() {
        "New Chat".to_owned()
    } else {
        out
    }
}
