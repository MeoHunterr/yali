use iced::Task;
use yali_core::AppCommand;

use crate::message::{CoordinatorCommand, CoordinatorEvent, UiMessage};
use crate::state::AppState;

impl AppState {
    pub fn update(&mut self, message: UiMessage) -> Task<UiMessage> {
        match message {
            UiMessage::CopyCode(code) => {
                self.last_copied_code = Some(code.clone());
                iced::clipboard::write(code)
            }
            UiMessage::CopyMessage {
                message_id,
                content,
            } => {
                self.studio.last_copied_message_id = Some(message_id);
                iced::clipboard::write(content)
            }
            UiMessage::CopyServerEndpoint => self.copy_server_endpoint(),
            UiMessage::MarkdownLinkClicked(url) => self.handle_markdown_link_click(url),
            UiMessage::ComposerAction(action) => {
                self.composer_content.perform(action);
                Task::none()
            }
            UiMessage::SubmitPrompt => {
                self.layout.chat_pinned_to_bottom = true;
                self.submit_prompt();
                self.snap_chat_to_bottom()
            }
            UiMessage::Stream(ev) => self.handle_stream_event_task(ev),
            UiMessage::CancelStream => {
                self.cancel_active_stream();
                Task::none()
            }
            UiMessage::SelectActiveModel(choice) => {
                self.apply_active_model(choice.id);
                Task::none()
            }
            UiMessage::WindowCloseRequested => self.request_window_close(),
            UiMessage::ForceExit | UiMessage::Coordinator(CoordinatorEvent::ExitReady) => {
                iced::exit()
            }
            msg @ (UiMessage::HubSearchQueryChanged(_) | UiMessage::HubCopyRepoId(_)) => {
                self.handle_hub_task_message(msg)
            }
            other => {
                self.handle_sync_message(other);
                Task::none()
            }
        }
    }

    fn handle_markdown_link_click(&mut self, raw_url: String) -> Task<UiMessage> {
        let Some(clean) = sanitize_copyable_url(&raw_url) else {
            self.show_error(
                "Blocked unsafe link (only clean http:// or https:// URLs can be copied).",
            );
            return Task::none();
        };
        self.show_notice(format!("Copied link: {clean}"));
        iced::clipboard::write(clean)
    }

    fn handle_sync_message(&mut self, message: UiMessage) {
        match message {
            UiMessage::SwitchView(view) => self.switch_view(view),
            UiMessage::NewChat => self.create_new_chat(),
            UiMessage::SelectConversation(id) => self.select_conversation(id),
            UiMessage::DeleteConversation(id) => self.delete_conversation(id),
            UiMessage::SearchChanged(query) => {
                self.fts_matched_ids = None;
                self.search_query = query.clone();
                self.dispatch(CoordinatorCommand::SearchConversations { query });
            }
            UiMessage::ProbeHardware => {
                self.dispatch(CoordinatorCommand::Core(AppCommand::ProbeHardware));
            }
            UiMessage::DismissBanner => self.clear_toast(),
            UiMessage::ToggleReasoning(msg_id) => {
                if let Some(stream) = self
                    .active_stream
                    .as_mut()
                    .filter(|s| s.assistant_message_id == msg_id)
                {
                    stream.reasoning_expanded = !stream.reasoning_expanded;
                }
                if let Some(entry) = self
                    .active_entries
                    .iter_mut()
                    .find(|e| e.message.id == msg_id)
                {
                    entry.reasoning_expanded = !entry.reasoning_expanded;
                }
            }
            other => self.handle_secondary_message(other),
        }
    }

    fn handle_secondary_message(&mut self, message: UiMessage) {
        match message {
            UiMessage::Coordinator(CoordinatorEvent::ThemeModeLoaded(mode)) => {
                self.apply_loaded_theme_mode(mode);
            }
            UiMessage::Coordinator(ev) => self.handle_coordinator_event(ev),
            other => {
                if !self.handle_layout_message(other.clone())
                    && !self.handle_model_ui_message(other.clone())
                    && !self.handle_studio_ux_message(other.clone())
                    && !self.handle_turn_action_message(other.clone())
                {
                    let _ = self.handle_hub_task_message(other);
                }
            }
        }
    }
}

pub(crate) fn sanitize_copyable_url(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return None;
    }
    let bytes = raw.as_bytes();
    let rest = if bytes.len() >= 8 && bytes[..8].eq_ignore_ascii_case(b"https://") {
        &raw[8..]
    } else if bytes.len() >= 7 && bytes[..7].eq_ignore_ascii_case(b"http://") {
        &raw[7..]
    } else {
        return None;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return None;
    }
    Some(raw.to_owned())
}
