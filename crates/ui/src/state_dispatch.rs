use std::time::Duration;

use iced::Task;
use iced::widget::{operation, scrollable, text_editor};
use yali_core::{AppCommand, MessageId};

use crate::layout_state::{shortcut_message, unfocus_all};
use crate::message::{CoordinatorCommand, CoordinatorEvent, UiMessage};
use crate::state::AppState;
use crate::views::chat::CHAT_FEED_SCROLL_ID;
use crate::views::chat::markdown_view::find_code_block_by_index;

const TOAST_AUTO_DISMISS_SECS: u64 = 4;
const CODE_COPY_FEEDBACK_SECS: u64 = 2;

impl AppState {
    pub fn update(&mut self, message: UiMessage) -> Task<UiMessage> {
        let prev_toast_id = self.toast.as_ref().map(|t| t.id);
        let task = self.dispatch_update(message);
        let next_toast_id = self.toast.as_ref().map(|t| t.id);
        if next_toast_id != prev_toast_id
            && let Some(id) = next_toast_id
        {
            let timer = Task::perform(
                async move {
                    tokio::time::sleep(Duration::from_secs(TOAST_AUTO_DISMISS_SECS)).await;
                    id
                },
                UiMessage::ToastExpired,
            );
            return Task::batch([task, timer]);
        }
        task
    }

    fn dispatch_update(&mut self, message: UiMessage) -> Task<UiMessage> {
        match message {
            UiMessage::Ignore => Task::none(),
            UiMessage::GlobalShortcut { key, shift } => {
                if let Some(mapped) = shortcut_message(Some(key), shift, self.active_view) {
                    self.dispatch_update(mapped)
                } else {
                    Task::none()
                }
            }
            UiMessage::CopyCode {
                message_id,
                code_index,
            } => self.copy_code_block(message_id, code_index),
            UiMessage::CodeCopyFeedbackExpired(seq) => {
                if self.studio.copy_code_seq == seq {
                    self.last_copied_code = None;
                }
                Task::none()
            }
            UiMessage::CopyMessage(message_id) => self.copy_message_content(message_id),
            UiMessage::CopyServerEndpoint => self.copy_server_endpoint(),
            UiMessage::CopyServerApiKey => self.copy_server_api_key(),
            UiMessage::CopyServerSnippet => self.copy_server_snippet(),
            UiMessage::MarkdownLinkClicked(url) => self.handle_markdown_link_click(url),
            UiMessage::ComposerAction(action) => {
                let is_edit = matches!(action, text_editor::Action::Edit(_));
                self.composer_content.perform(action);
                if is_edit {
                    self.refresh_composer_metrics();
                }
                Task::none()
            }
            UiMessage::ComposerPaste => iced::clipboard::read().map(UiMessage::ClipboardTextRead),
            UiMessage::ClipboardTextRead(text) => {
                self.handle_clipboard_text_read(text);
                Task::none()
            }
            UiMessage::FileDropped(path) => {
                self.handle_file_dropped(path);
                Task::none()
            }
            UiMessage::ScrollChatToBottom => {
                self.layout.chat_pinned_to_bottom = true;
                self.layout.show_scroll_to_bottom = false;
                operation::snap_to(CHAT_FEED_SCROLL_ID, scrollable::RelativeOffset::END)
            }
            UiMessage::SubmitPrompt => {
                if self.has_blocking_overlay() {
                    return Task::none();
                }
                self.layout.chat_pinned_to_bottom = true;
                self.layout.show_scroll_to_bottom = false;
                self.submit_prompt();
                self.snap_chat_to_bottom()
            }
            other => self.dispatch_overlay_or_async(other),
        }
    }

    fn dispatch_overlay_or_async(&mut self, message: UiMessage) -> Task<UiMessage> {
        match message {
            UiMessage::Stream(ev) => self.handle_stream_event_task(ev, 1),
            UiMessage::StreamBatch { event, delta_count } => {
                self.handle_stream_event_task(event, delta_count.max(1))
            }
            UiMessage::CancelStream => {
                self.cancel_active_stream();
                Task::none()
            }
            UiMessage::ToggleModelSwitcher => {
                self.toggle_model_switcher();
                if self.layout.model_switcher_open {
                    unfocus_all()
                } else {
                    Task::none()
                }
            }
            UiMessage::ToggleDownloadDrawer => {
                self.hub.download_drawer_open = !self.hub.download_drawer_open;
                if self.hub.download_drawer_open {
                    self.layout.model_switcher_open = false;
                    unfocus_all()
                } else {
                    Task::none()
                }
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
            UiMessage::Settings(action) => self.handle_settings_action(action),
            other => {
                self.handle_sync_message(other);
                Task::none()
            }
        }
    }

    fn copy_code_block(&mut self, message_id: MessageId, code_index: usize) -> Task<UiMessage> {
        let code = self
            .active_entries
            .iter()
            .find(|e| e.message.id == message_id)
            .and_then(|e| find_code_block_by_index(e.markdown.items(), code_index))
            .map(str::to_owned);
        let Some(code) = code else {
            return Task::none();
        };
        self.studio.copy_code_seq = self.studio.copy_code_seq.saturating_add(1);
        let seq = self.studio.copy_code_seq;
        self.last_copied_code = Some((message_id, code_index));
        let timer = Task::perform(
            async move {
                tokio::time::sleep(Duration::from_secs(CODE_COPY_FEEDBACK_SECS)).await;
                seq
            },
            UiMessage::CodeCopyFeedbackExpired,
        );
        Task::batch([iced::clipboard::write(code), timer])
    }

    fn copy_message_content(&mut self, message_id: MessageId) -> Task<UiMessage> {
        let content = self
            .active_entries
            .iter()
            .find(|e| e.message.id == message_id)
            .map(|e| e.message.content.clone());
        let Some(content) = content else {
            return Task::none();
        };
        self.studio.last_copied_message_id = Some(message_id);
        iced::clipboard::write(content)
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
            UiMessage::DeleteConversation(id) => {
                self.pending_confirm = None;
                self.delete_conversation(id);
            }
            UiMessage::RequestConfirm(target) => self.handle_confirm_request(target),
            UiMessage::CancelConfirm => self.pending_confirm = None,
            UiMessage::SearchChanged(query) => {
                self.fts_matched_ids = None;
                self.search_query = query.clone();
                self.dispatch(CoordinatorCommand::SearchConversations { query });
            }
            UiMessage::ProbeHardware => {
                self.dispatch(CoordinatorCommand::Core(AppCommand::ProbeHardware));
            }
            UiMessage::DismissBanner => self.clear_toast(),
            UiMessage::ToastExpired(id) => {
                if self.toast.as_ref().is_some_and(|t| t.id == id) {
                    self.clear_toast();
                }
            }
            UiMessage::ToggleReasoning(msg_id) => {
                if let Some(stream) = self
                    .active_stream
                    .as_mut()
                    .filter(|s| s.assistant_message_id == msg_id)
                {
                    stream.reasoning_expanded = !stream.reasoning_expanded;
                    stream.reasoning_user_toggled = true;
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

    fn handle_confirm_request(&mut self, target: crate::message::PendingConfirm) {
        if !self.settings.confirm_before_delete {
            match target {
                crate::message::PendingConfirm::DeleteConversation(id) => {
                    self.delete_conversation(id);
                    return;
                }
                crate::message::PendingConfirm::DeleteModel(id) => {
                    self.remove_model(id);
                    return;
                }
                crate::message::PendingConfirm::CancelDownload(_) => {}
            }
        }
        self.pending_confirm = Some(target);
    }

    fn handle_secondary_message(&mut self, message: UiMessage) {
        match message {
            UiMessage::Coordinator(CoordinatorEvent::ThemeModeLoaded(mode)) => {
                self.apply_loaded_theme_mode(mode);
            }
            UiMessage::Coordinator(ev) => self.handle_coordinator_event(ev),
            other => {
                if !self.handle_layout_message(other.clone())
                    && !self.handle_preload_message(other.clone())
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
