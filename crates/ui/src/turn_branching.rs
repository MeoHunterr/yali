use yali_core::{ConversationId, ExportFormat, MessageId, Role};

use crate::message::CoordinatorCommand;
use crate::state::{AppState, now_unix_ms};

const CONTINUE_PROMPT: &str = "Continue from where you left off without repeating.";

impl AppState {
    pub(crate) fn switch_branch(&mut self, target_msg_id: MessageId) {
        if self.is_streaming() {
            return;
        }
        let Some(conv_id) = self.active_conversation_id.clone() else {
            return;
        };
        let Some(conv) = self.conversations.iter_mut().find(|c| c.id == conv_id) else {
            return;
        };
        conv.normalize_linear_parents();
        let active_edges: Vec<(MessageId, MessageId)> = conv
            .active_branch()
            .into_iter()
            .filter_map(|m| m.parent_id.clone().map(|pid| (pid, m.id.clone())))
            .collect();
        for (pid, cid) in active_edges {
            self.studio.branch_memory.insert(pid, cid);
        }
        if let Some(pid) = conv
            .messages
            .iter()
            .find(|m| m.id == target_msg_id)
            .and_then(|m| m.parent_id.clone())
        {
            self.studio.branch_memory.insert(pid, target_msg_id.clone());
        }
        let Some(leaf_id) = conv.select_branch(&target_msg_id, Some(&self.studio.branch_memory))
        else {
            return;
        };
        self.studio.clear_edit_draft();
        self.layout.hovered_message_id = None;
        self.rebuild_active_entries();
        self.dispatch(CoordinatorCommand::SetActiveLeaf {
            conversation_id: conv_id,
            active_leaf_id: Some(leaf_id),
        });
    }

    pub(crate) fn continue_assistant_turn(&mut self, asst_msg_id: MessageId) {
        if self.is_streaming() {
            return;
        }
        let Some(model) = self.require_selected_model() else {
            return;
        };
        let Some((conv_id, is_empty, has_prior_images)) =
            self.inspect_continue_target(&asst_msg_id)
        else {
            return;
        };
        if is_empty {
            self.regenerate_assistant_turn(asst_msg_id);
            return;
        }
        if has_prior_images && !self.check_vision_attachment_allowed() {
            return;
        }
        let (Ok(user_id), Ok(new_asst_id)) = (
            MessageId::new(self.next_unique_token("msg")),
            MessageId::new(self.next_unique_token("msg")),
        ) else {
            return;
        };
        let Some((conv_for_storage, history, params)) = self.append_branch_user_turn(
            &model,
            crate::turn_actions::BranchUserTurn {
                conv_id: conv_id.clone(),
                parent: crate::turn_actions::BranchParent::Explicit(Some(asst_msg_id)),
                title_seed: None,
                content: CONTINUE_PROMPT.to_owned(),
                images: Vec::new(),
                user_id,
                asst_id: new_asst_id.clone(),
                now: now_unix_ms(),
            },
        ) else {
            return;
        };
        self.launch_turn_stream(crate::turn_actions::TurnStreamRequest {
            conv_id,
            asst_id: new_asst_id,
            model,
            conv_for_storage,
            messages: history,
            params,
            sync_messages: false,
        });
    }

    fn inspect_continue_target(
        &self,
        asst_msg_id: &MessageId,
    ) -> Option<(ConversationId, bool, bool)> {
        let conv_id = self.active_conversation_id.clone()?;
        let conv = self.conversations.iter().find(|c| c.id == conv_id)?;
        let chain = conv.path_to_message(asst_msg_id)?;
        let target = chain.last().filter(|m| m.role == Role::Assistant)?;
        let is_empty = target.content.trim().is_empty();
        let has_prior_images = chain.iter().any(|m| !m.images.is_empty());
        Some((conv_id, is_empty, has_prior_images))
    }

    pub(crate) fn fork_conversation_here(&mut self, up_to_msg_id: MessageId) {
        let Some(active_id) = self.active_conversation_id.clone() else {
            return;
        };
        let Ok(new_id) = ConversationId::new(self.next_unique_token("conv")) else {
            return;
        };
        let Some(src) = self.conversations.iter().find(|c| c.id == active_id) else {
            return;
        };
        let Ok(forked) = src.fork_up_to(&up_to_msg_id, new_id.clone(), None, now_unix_ms()) else {
            return;
        };
        let msg_count = forked.messages.len();
        let title = forked.title.clone();
        let params = forked.params.clone();
        self.conversations.insert(0, forked.clone());
        self.active_conversation_id = Some(new_id);
        self.studio.editing_message_id = None;
        self.studio.sync_inputs_from_params(&params);
        self.rebuild_active_entries();
        self.show_notice(format!("Forked '{title}' ({msg_count} messages)"));
        self.dispatch(CoordinatorCommand::SaveConversation(forked));
    }

    pub(crate) fn export_active_conversation(&mut self, format: ExportFormat) {
        let Some(conv) = self.active_conversation().cloned() else {
            self.show_error("Select a conversation to export.");
            return;
        };
        self.clear_toast();
        self.dispatch(CoordinatorCommand::ExportConversation {
            conversation: Box::new(conv),
            format,
        });
    }
}
