use iced::widget::text_editor;
use yali_core::{
    AppCommand, ChatMessage, Conversation, ConversationId, GenerationParams, InferenceRequest,
    MessageId, ModelDescriptor, RequestId, Role,
};

use crate::message::{ActiveView, BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent};
use crate::state::{ActiveStream, AppState, MessageEntry, now_unix_ms};

impl AppState {
    pub(crate) fn create_new_chat(&mut self) {
        let raw_id = self.next_unique_token("conv");
        let Ok(id) = ConversationId::new(raw_id) else {
            return;
        };
        let now = now_unix_ms();
        let conv = Conversation {
            id: id.clone(),
            title: "New Chat".to_owned(),
            model_id: self.active_model_id.clone(),
            params: GenerationParams::default(),
            messages: Vec::new(),
            created_at_unix_ms: now,
            updated_at_unix_ms: now,
        };
        self.conversations.insert(0, conv.clone());
        self.active_conversation_id = Some(id);
        self.active_entries.clear();
        self.active_view = ActiveView::Chat;
        self.error_banner = None;
        self.dispatch(CoordinatorCommand::SaveConversation(conv));
    }

    pub(crate) fn select_conversation(&mut self, id: ConversationId) {
        self.active_conversation_id = Some(id.clone());
        self.active_view = ActiveView::Chat;
        if let Some(model_id) = self
            .conversations
            .iter()
            .find(|c| c.id == id)
            .and_then(|c| c.model_id.clone())
            && self.models.iter().any(|m| m.id == model_id)
        {
            self.active_model_id = Some(model_id);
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
        self.active_entries = conv
            .messages
            .iter()
            .cloned()
            .map(MessageEntry::from_message)
            .collect();
    }

    pub(crate) fn submit_prompt(&mut self) {
        if self.is_streaming() {
            return;
        }
        let raw_prompt = self.composer_content.text();
        let prompt = raw_prompt.trim();
        if prompt.is_empty() {
            return;
        }
        let Some(model) = self
            .active_model_id
            .as_deref()
            .and_then(|id| self.models.iter().find(|m| m.id == id))
            .cloned()
        else {
            self.error_banner =
                Some("Register and select a model before sending a prompt.".to_owned());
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
        let now = now_unix_ms();
        let Some((conv_for_storage, params, messages)) =
            self.append_turn_messages(&conv_id, &model.id, prompt, user_id, asst_id.clone(), now)
        else {
            return;
        };
        let request_id = RequestId::new(self.allocate_request_seq());
        let offload_plan = self.offload_plans.get(&model.id).copied();
        self.composer_content = text_editor::Content::new();
        self.error_banner = None;
        self.active_stream = Some(ActiveStream::new(request_id, conv_id, asst_id));
        self.dispatch(CoordinatorCommand::StartChatStream {
            conversation: Box::new(conv_for_storage),
            request: Box::new(InferenceRequest {
                request_id,
                model,
                messages,
                params,
                offload_plan,
            }),
        });
    }

    fn append_turn_messages(
        &mut self,
        conv_id: &ConversationId,
        model_id: &str,
        prompt: &str,
        user_id: MessageId,
        asst_id: MessageId,
        now: i64,
    ) -> Option<(Conversation, GenerationParams, Vec<ChatMessage>)> {
        let idx = self.conversations.iter().position(|c| &c.id == conv_id)?;
        let mut conv = self.conversations.remove(idx);
        if conv.messages.is_empty() && conv.title == "New Chat" {
            conv.title = summarize_title(prompt);
        }
        conv.model_id = Some(model_id.to_owned());
        conv.updated_at_unix_ms = now.max(conv.created_at_unix_ms);

        let user_msg = ChatMessage {
            id: user_id,
            conversation_id: conv_id.clone(),
            role: Role::User,
            content: prompt.to_owned(),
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
            } => {
                self.models = models;
                for (id, plan) in offload_plans {
                    self.offload_plans.insert(id, plan);
                }
                if self.active_model_id.is_none()
                    || !self
                        .models
                        .iter()
                        .any(|m| Some(m.id.as_str()) == self.active_model_id.as_deref())
                {
                    self.active_model_id = self.models.first().map(|m| m.id.clone());
                }
                self.status_notice = notice;
            }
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
                self.status_notice = Some(notice);
            }
            CoordinatorEvent::Error(err) => {
                self.hub.search_loading = false;
                self.hub.details_loading = false;
                self.error_banner = Some(err);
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
        self.hardware = snapshot.hardware;
        self.hub.downloads = snapshot.downloads;
        self.hub.hf_token_configured = snapshot.hf_token.is_some();
        self.hf_token_input = snapshot.hf_token.unwrap_or_default();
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
            self.rebuild_active_entries();
        }
    }

    fn apply_registered_model(
        &mut self,
        model: ModelDescriptor,
        offload_plan: Option<yali_core::OffloadPlan>,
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
        self.gguf_name_input.clear();
        self.status_notice = Some(notice);
        self.error_banner = None;
    }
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
