use iced::widget::text_editor;
use yali_core::{
    AppCommand, ChatMessage, Conversation, ConversationId, GenerationParams, ImageAttachment,
    InferenceRequest, MessageId, ModelDescriptor, PendingAttachment, RequestId, Role,
    TextAttachment, attachments_exceed_inline_budget, format_prompt_with_documents,
};

use crate::layout_state::format_model_attribution;
use crate::message::{ActiveView, CoordinatorCommand};
use crate::state::{ActiveStream, AppState, MessageEntry, now_unix_ms};
use crate::title_summary::{is_default_chat_title, summarize_title};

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
            active_leaf_id: None,
            created_at_unix_ms: now,
            updated_at_unix_ms: now,
        };
        self.conversations.insert(0, conv.clone());
        self.active_conversation_id = Some(id);
        self.active_entries.clear();
        self.layout.chat_pinned_to_bottom = true;
        self.layout.show_scroll_to_bottom = false;
        self.layout.hovered_message_id = None;
        self.studio.clear_edit_draft();
        self.studio.sync_inputs_from_params(&params);
        self.switch_view(ActiveView::Chat);
        self.clear_toast();
        self.dispatch(CoordinatorCommand::SaveConversation(conv));
    }

    pub(crate) fn select_conversation(&mut self, id: ConversationId) {
        self.active_conversation_id = Some(id.clone());
        self.layout.chat_pinned_to_bottom = true;
        self.layout.show_scroll_to_bottom = false;
        self.layout.hovered_message_id = None;
        self.switch_view(ActiveView::Chat);
        self.studio.clear_edit_draft();
        if let Some(conv) = self.conversations.iter().find(|c| c.id == id) {
            if self.active_model_id.is_some()
                && let Some(model_id) = conv.model_id.clone()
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
            .active_branch()
            .into_iter()
            .map(|msg| {
                let nav = conv.sibling_nav(&msg.id);
                let mut entry = MessageEntry::from_message(msg.clone()).with_sibling_nav(nav);
                entry.reasoning_expanded = self.settings.expand_reasoning_by_default;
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
        let Some(sub) = self.prepare_prompt_submission() else {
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
            &sub.model,
            &sub.initial_content,
            &sub.title_seed,
            sub.images,
            user_id.clone(),
            asst_id.clone(),
            now_unix_ms(),
        ) else {
            return;
        };
        self.composer_content = text_editor::Content::new();
        self.composer_has_text = false;
        self.composer_draft_tokens = 0;
        self.studio.pending_attachments.clear();
        if sub.deferred_docs.is_empty() {
            self.launch_turn_stream(
                conv_id,
                asst_id,
                sub.model,
                conv_for_storage,
                messages,
                params,
                false,
            );
        } else {
            self.launch_turn_stream_with_docs(
                conv_id,
                user_id,
                asst_id,
                sub.model,
                conv_for_storage,
                messages,
                params,
                sub.raw_prompt,
                sub.deferred_docs,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn launch_turn_stream_with_docs(
        &mut self,
        conv_id: ConversationId,
        user_id: MessageId,
        asst_id: MessageId,
        model: ModelDescriptor,
        conv_for_storage: Conversation,
        messages: Vec<ChatMessage>,
        params: GenerationParams,
        raw_prompt: String,
        documents: Vec<TextAttachment>,
    ) {
        let request_id = RequestId::new(self.allocate_request_seq());
        let offload_plan = self.offload_plans.get(&model.id).copied();
        self.clear_toast();
        self.layout.chat_pinned_to_bottom = true;
        self.active_stream = Some(ActiveStream::new(request_id, conv_id, asst_id));
        self.dispatch(CoordinatorCommand::StartChatStreamWithDocs {
            conversation: Box::new(conv_for_storage),
            request: Box::new(InferenceRequest {
                request_id,
                model,
                messages,
                params,
                offload_plan,
            }),
            user_message_id: user_id,
            raw_prompt,
            documents,
            sync_messages: false,
        });
    }

    fn prepare_prompt_submission(&mut self) -> Option<PreparedSubmission> {
        if self.is_streaming() {
            return None;
        }
        let raw_prompt = self.composer_content.text();
        let prompt = raw_prompt.trim();
        if prompt.is_empty() && self.studio.pending_attachments.is_empty() {
            return None;
        }
        let model = self.resolve_active_model_for_send()?;
        let (text_files, images) = split_pending_attachments(&self.studio.pending_attachments);
        if !images.is_empty() && !self.validate_vision_for_model(&model) {
            return None;
        }
        let (initial_content, deferred_docs) = plan_document_injection(
            &model,
            self.active_params().context_length,
            prompt,
            text_files,
        );
        let title_seed = if prompt.is_empty() {
            self.studio
                .pending_attachments
                .first()
                .map_or("Attachment", PendingAttachment::filename)
                .to_owned()
        } else {
            prompt.to_owned()
        };
        Some(PreparedSubmission {
            model,
            initial_content,
            raw_prompt: prompt.to_owned(),
            title_seed,
            images,
            deferred_docs,
        })
    }

    fn resolve_active_model_for_send(&mut self) -> Option<ModelDescriptor> {
        let model = self
            .active_model_id
            .as_deref()
            .and_then(|id| self.models.iter().find(|m| m.id == id))
            .cloned();
        if model.is_none() {
            self.show_error("Register and select a model before sending a prompt.");
        }
        model
    }

    fn validate_vision_for_model(&mut self, model: &ModelDescriptor) -> bool {
        if !model.is_vision_capable() {
            self.show_error(
                "Selected model does not support Vision attachments (attach an mmproj in Library or select a Vision model).",
            );
            return false;
        }
        if !self.active_params().vision_enabled {
            self.show_error(
                "Vision is turned OFF — enable the Vision toggle chip to send image attachments.",
            );
            return false;
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn append_turn_messages(
        &mut self,
        conv_id: &ConversationId,
        model: &ModelDescriptor,
        prompt: &str,
        title_seed: &str,
        images: Vec<ImageAttachment>,
        user_id: MessageId,
        asst_id: MessageId,
        now: i64,
    ) -> Option<(Conversation, GenerationParams, Vec<ChatMessage>)> {
        let idx = self.conversations.iter().position(|c| &c.id == conv_id)?;
        let mut conv = self.conversations.remove(idx);
        conv.normalize_linear_parents();
        if conv.messages.is_empty() && is_default_chat_title(&conv.title) {
            conv.title = summarize_title(title_seed);
        }
        conv.model_id = Some(model.id.clone());
        conv.updated_at_unix_ms = now.max(conv.created_at_unix_ms);
        conv.messages.push(ChatMessage {
            id: user_id.clone(),
            conversation_id: conv_id.clone(),
            parent_id: conv.active_leaf().cloned(),
            role: Role::User,
            content: prompt.to_owned(),
            images,
            reasoning_content: None,
            model_label: None,
            metrics: None,
            created_at_unix_ms: conv.updated_at_unix_ms,
        });
        conv.active_leaf_id = Some(user_id.clone());
        let conv_for_storage = conv.clone();
        let history = conv
            .path_to_message(&user_id)
            .unwrap_or_default()
            .into_iter()
            .cloned()
            .collect();
        let params = conv.params.clone();
        conv.messages.push(ChatMessage {
            id: asst_id.clone(),
            conversation_id: conv_id.clone(),
            parent_id: Some(user_id),
            role: Role::Assistant,
            content: String::new(),
            images: Vec::new(),
            reasoning_content: None,
            model_label: Some(format_model_attribution(model)),
            metrics: None,
            created_at_unix_ms: conv.updated_at_unix_ms.saturating_add(1),
        });
        conv.active_leaf_id = Some(asst_id);
        self.conversations.insert(0, conv);
        self.rebuild_active_entries();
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
}

struct PreparedSubmission {
    model: ModelDescriptor,
    initial_content: String,
    raw_prompt: String,
    title_seed: String,
    images: Vec<ImageAttachment>,
    deferred_docs: Vec<TextAttachment>,
}

fn plan_document_injection(
    model: &ModelDescriptor,
    ctx_length: u32,
    prompt: &str,
    text_files: Vec<TextAttachment>,
) -> (String, Vec<TextAttachment>) {
    let effective_ctx = model
        .gguf
        .as_ref()
        .map_or(ctx_length, |g| ctx_length.min(g.context_length.max(1)));
    if !text_files.is_empty() && attachments_exceed_inline_budget(&text_files, effective_ctx) {
        (prompt.to_owned(), text_files)
    } else {
        (
            format_prompt_with_documents(prompt, &text_files),
            Vec::new(),
        )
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
