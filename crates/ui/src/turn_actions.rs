use yali_core::{
    ChatMessage, Conversation, ConversationId, ImageAttachment, InferenceRequest, MessageId,
    ModelDescriptor, RequestId, Role,
};

use crate::layout_state::format_model_attribution;
use crate::message::{CoordinatorCommand, UiMessage};
use crate::state::{ActiveStream, AppState, now_unix_ms};
use crate::title_summary::{is_default_chat_title, summarize_title};

impl AppState {
    pub(crate) fn handle_turn_action_message(&mut self, msg: UiMessage) -> bool {
        match msg {
            UiMessage::BeginEditMessage(msg_id) => {
                if !self.is_streaming()
                    && let Some(content) = self
                        .active_entries
                        .iter()
                        .find(|e| e.message.id == msg_id && e.message.role == Role::User)
                        .map(|e| e.message.content.clone())
                {
                    self.studio.set_edit_draft(&content);
                    self.studio.editing_message_id = Some(msg_id);
                }
            }
            UiMessage::EditDraftAction(action) => {
                self.studio.edit_draft_content.perform(action);
            }
            UiMessage::CancelEditMessage => self.studio.clear_edit_draft(),
            UiMessage::ConfirmEditAndRegenerate => self.edit_and_regenerate(false),
            UiMessage::ForkEditAndRegenerate => self.edit_and_regenerate(true),
            UiMessage::RegenerateResponse(asst_id) => self.regenerate_assistant_turn(asst_id),
            UiMessage::ContinueResponse(asst_id) => self.continue_assistant_turn(asst_id),
            UiMessage::SwitchBranch(msg_id) => self.switch_branch(msg_id),
            UiMessage::ForkConversationHere(msg_id) => self.fork_conversation_here(msg_id),
            UiMessage::ExportConversation(format) => self.export_active_conversation(format),
            _ => return false,
        }
        true
    }

    pub(crate) fn require_selected_model(&mut self) -> Option<ModelDescriptor> {
        let model = self
            .active_model_id
            .as_deref()
            .and_then(|id| self.models.iter().find(|m| m.id == id))
            .cloned();
        if model.is_none() {
            self.show_error("Register and select a model before running generation.");
        }
        model
    }

    fn edit_and_regenerate(&mut self, fork_first: bool) {
        let Some((active_id, target_msg_id, edited_text, existing_images, model)) =
            self.validate_edit_turn()
        else {
            return;
        };
        let (target_conv_id, parent_for_user) = if fork_first {
            let Some(fork_id) = self.fork_before_message(&active_id, &target_msg_id) else {
                return;
            };
            let leaf = self
                .conversations
                .iter()
                .find(|c| c.id == fork_id)
                .and_then(|c| c.active_leaf().cloned());
            (fork_id, leaf)
        } else {
            let parent = self.resolve_message_parent(&active_id, &target_msg_id);
            (active_id, parent)
        };
        let (Ok(new_user_id), Ok(new_asst_id)) = (
            MessageId::new(self.next_unique_token("msg")),
            MessageId::new(self.next_unique_token("msg")),
        ) else {
            return;
        };
        let Some((conv_for_storage, history, params)) = self.append_branch_user_turn(
            &target_conv_id,
            parent_for_user,
            &model,
            edited_text,
            existing_images,
            new_user_id,
            new_asst_id.clone(),
            now_unix_ms(),
        ) else {
            return;
        };
        self.studio.clear_edit_draft();
        self.launch_turn_stream(
            target_conv_id,
            new_asst_id,
            model,
            conv_for_storage,
            history,
            params,
            false,
        );
    }

    fn validate_edit_turn(
        &mut self,
    ) -> Option<(
        ConversationId,
        MessageId,
        String,
        Vec<ImageAttachment>,
        ModelDescriptor,
    )> {
        if self.is_streaming() {
            return None;
        }
        let target_msg_id = self.studio.editing_message_id.clone()?;
        let raw_edit = self.studio.edit_draft_text();
        let edited_text = raw_edit.trim().to_owned();
        let model = self.require_selected_model()?;
        let active_id = self.active_conversation_id.clone()?;
        let existing_images: Vec<ImageAttachment> = self
            .conversations
            .iter()
            .find(|c| c.id == active_id)
            .and_then(|c| c.messages.iter().find(|m| m.id == target_msg_id))
            .map_or_else(Vec::new, |m| m.images.clone());

        if edited_text.is_empty() && existing_images.is_empty() {
            self.show_error("Edited message must not be empty.");
            return None;
        }
        if !existing_images.is_empty() && !self.check_vision_attachment_allowed() {
            return None;
        }
        Some((
            active_id,
            target_msg_id,
            edited_text,
            existing_images,
            model,
        ))
    }

    fn resolve_message_parent(
        &mut self,
        conv_id: &ConversationId,
        msg_id: &MessageId,
    ) -> Option<MessageId> {
        let conv = self.conversations.iter_mut().find(|c| &c.id == conv_id)?;
        conv.normalize_linear_parents();
        conv.messages
            .iter()
            .find(|m| &m.id == msg_id)
            .and_then(|m| m.parent_id.clone())
    }

    fn fork_before_message(
        &mut self,
        source_id: &ConversationId,
        target_msg_id: &MessageId,
    ) -> Option<ConversationId> {
        let new_id = ConversationId::new(self.next_unique_token("conv")).ok()?;
        let now = now_unix_ms();
        let src = self.conversations.iter().find(|c| &c.id == source_id)?;
        let chain = src.path_to_message(target_msg_id)?;
        let forked = if chain.len() <= 1 {
            Conversation {
                id: new_id.clone(),
                title: format!("{} (Fork)", src.title),
                model_id: src.model_id.clone(),
                params: src.params.clone(),
                messages: Vec::new(),
                active_leaf_id: None,
                created_at_unix_ms: now,
                updated_at_unix_ms: now,
            }
        } else {
            let prev_id = chain[chain.len() - 2].id.clone();
            src.fork_up_to(&prev_id, new_id.clone(), None, now).ok()?
        };
        self.conversations.insert(0, forked);
        self.active_conversation_id = Some(new_id.clone());
        Some(new_id)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn append_branch_user_turn(
        &mut self,
        conv_id: &ConversationId,
        parent_id: Option<MessageId>,
        model: &ModelDescriptor,
        content: String,
        images: Vec<ImageAttachment>,
        user_id: MessageId,
        asst_id: MessageId,
        now: i64,
    ) -> Option<(Conversation, Vec<ChatMessage>, yali_core::GenerationParams)> {
        let idx = self.conversations.iter().position(|c| &c.id == conv_id)?;
        let mut conv = self.conversations.remove(idx);
        conv.normalize_linear_parents();
        if conv.messages.is_empty() && is_default_chat_title(&conv.title) {
            conv.title = summarize_title(&content);
        }
        conv.model_id = Some(model.id.clone());
        conv.updated_at_unix_ms = now.max(conv.created_at_unix_ms);
        if let Some(ref pid) = parent_id {
            self.studio
                .branch_memory
                .insert(pid.clone(), user_id.clone());
        }
        conv.messages.push(ChatMessage {
            id: user_id.clone(),
            conversation_id: conv_id.clone(),
            parent_id,
            role: Role::User,
            content,
            images,
            reasoning_content: None,
            model_label: None,
            metrics: None,
            created_at_unix_ms: conv.updated_at_unix_ms,
        });
        conv.active_leaf_id = Some(user_id.clone());
        let conv_for_storage = conv.clone();
        let history: Vec<ChatMessage> = conv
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
        Some((conv_for_storage, history, params))
    }

    pub(crate) fn regenerate_assistant_turn(&mut self, asst_msg_id: MessageId) {
        let Some((conv_id, model, parent_id, history)) =
            self.prepare_regenerate_target(&asst_msg_id)
        else {
            return;
        };
        let Ok(new_asst_id) = MessageId::new(self.next_unique_token("msg")) else {
            return;
        };
        let Some(idx) = self.conversations.iter().position(|c| c.id == conv_id) else {
            return;
        };
        let mut conv = self.conversations.remove(idx);
        self.studio
            .branch_memory
            .insert(parent_id.clone(), new_asst_id.clone());
        conv.model_id = Some(model.id.clone());
        conv.updated_at_unix_ms = now_unix_ms().max(conv.created_at_unix_ms);
        conv.active_leaf_id = Some(parent_id.clone());
        let (conv_for_storage, params) = (conv.clone(), conv.params.clone());
        conv.messages.push(ChatMessage {
            id: new_asst_id.clone(),
            conversation_id: conv_id.clone(),
            parent_id: Some(parent_id),
            role: Role::Assistant,
            content: String::new(),
            images: Vec::new(),
            reasoning_content: None,
            model_label: Some(format_model_attribution(&model)),
            metrics: None,
            created_at_unix_ms: conv.updated_at_unix_ms.saturating_add(1),
        });
        conv.active_leaf_id = Some(new_asst_id.clone());
        self.conversations.insert(0, conv);
        self.rebuild_active_entries();
        self.launch_turn_stream(
            conv_id,
            new_asst_id,
            model,
            conv_for_storage,
            history,
            params,
            false,
        );
    }

    fn prepare_regenerate_target(
        &mut self,
        asst_msg_id: &MessageId,
    ) -> Option<(ConversationId, ModelDescriptor, MessageId, Vec<ChatMessage>)> {
        if self.is_streaming() {
            return None;
        }
        let model = self.require_selected_model()?;
        let conv_id = self.active_conversation_id.clone()?;
        let conv = self.conversations.iter_mut().find(|c| c.id == conv_id)?;
        conv.normalize_linear_parents();
        let parent_id = conv
            .messages
            .iter()
            .find(|m| &m.id == asst_msg_id && m.role == Role::Assistant)
            .and_then(|m| m.parent_id.clone())?;
        let history: Vec<ChatMessage> = conv
            .path_to_message(&parent_id)?
            .into_iter()
            .cloned()
            .collect();
        if history.is_empty() {
            return None;
        }
        let has_prior_images = history.iter().any(|m| !m.images.is_empty());
        if has_prior_images && !self.check_vision_attachment_allowed() {
            return None;
        }
        Some((conv_id, model, parent_id, history))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn launch_turn_stream(
        &mut self,
        conv_id: ConversationId,
        asst_id: MessageId,
        model: ModelDescriptor,
        conv_for_storage: Conversation,
        messages: Vec<ChatMessage>,
        params: yali_core::GenerationParams,
        sync_messages: bool,
    ) {
        let request_id = RequestId::new(self.allocate_request_seq());
        let offload_plan = self.offload_plans.get(&model.id).copied();
        self.clear_toast();
        self.layout.chat_pinned_to_bottom = true;
        self.layout.show_scroll_to_bottom = false;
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
            sync_messages,
        });
    }
}
