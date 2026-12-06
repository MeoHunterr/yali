use std::collections::{HashMap, HashSet};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use iced::keyboard::{self, Key, key::Named};
use iced::widget::{markdown, text_editor};
use iced::{Subscription, Task, Theme};
use tokio::sync::mpsc;
use yali_core::{
    AppCommand, BackendKind, ChatMessage, Conversation, ConversationId, HardwareProfile, MessageId,
    ModelDescriptor, OffloadPlan, RequestId, ThemeMode,
};

use crate::coordinator;
use crate::hub_state::HubState;
use crate::layout_state::{LayoutState, shortcut_message};
use crate::message::{
    ActiveView, CoordinatorCommand, CoordinatorEvent, ModelChoice, RemoteBackendOption,
    StudioSettings, Toast, ToastKind, UiMessage,
};
use crate::server_state::ServerUiState;
use crate::studio_state::StudioUxState;
use crate::theme;

#[derive(Debug)]
pub struct MessageEntry {
    pub message: ChatMessage,
    pub markdown: markdown::Content,
    pub reasoning_expanded: bool,
}

impl MessageEntry {
    pub fn from_message(message: ChatMessage) -> Self {
        let markdown = markdown::Content::parse(&message.content);
        Self {
            message,
            markdown,
            reasoning_expanded: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ActiveStream {
    pub request_id: RequestId,
    pub conversation_id: ConversationId,
    pub assistant_message_id: MessageId,
    pub started_at: Instant,
    pub first_token_at: Option<Instant>,
    pub delta_chunks: u32,
    pub live_tps: f64,
    pub live_content: String,
    pub live_reasoning: String,
    pub reasoning_expanded: bool,
}

impl ActiveStream {
    pub(crate) fn new(
        request_id: RequestId,
        conversation_id: ConversationId,
        assistant_message_id: MessageId,
    ) -> Self {
        Self {
            request_id,
            conversation_id,
            assistant_message_id,
            started_at: Instant::now(),
            first_token_at: None,
            delta_chunks: 0,
            live_tps: 0.0,
            live_content: String::new(),
            live_reasoning: String::new(),
            reasoning_expanded: true,
        }
    }
}

#[derive(Debug)]
pub struct AppState {
    pub active_view: ActiveView,
    pub conversations: Vec<Conversation>,
    pub active_conversation_id: Option<ConversationId>,
    pub active_entries: Vec<MessageEntry>,
    pub search_query: String,
    pub fts_matched_ids: Option<HashSet<ConversationId>>,
    pub models: Vec<ModelDescriptor>,
    pub offload_plans: HashMap<String, OffloadPlan>,
    pub active_model_id: Option<String>,
    pub hardware: Option<HardwareProfile>,
    pub settings: StudioSettings,
    pub composer_content: text_editor::Content,
    pub active_stream: Option<ActiveStream>,
    pub toast: Option<Toast>,
    pub last_copied_code: Option<String>,
    pub gguf_path_input: String,
    pub gguf_name_input: String,
    pub gguf_supports_reasoning: bool,
    pub llama_binary_input: String,
    pub remote_backend_input: RemoteBackendOption,
    pub remote_url_input: String,
    pub remote_api_key_input: String,
    pub remote_model_id_input: String,
    pub hf_token_input: String,
    pub default_models_dir_input: String,
    pub hub: HubState,
    pub server: ServerUiState,
    pub studio: StudioUxState,
    pub layout: LayoutState,
    pub theme_mode: ThemeMode,
    pub(crate) coordinator_tx: Option<mpsc::Sender<CoordinatorCommand>>,
    next_id_seq: u64,
}

impl Default for AppState {
    fn default() -> Self {
        let settings = StudioSettings::default();
        Self {
            active_view: ActiveView::Chat,
            conversations: Vec::new(),
            active_conversation_id: None,
            active_entries: Vec::new(),
            search_query: String::new(),
            fts_matched_ids: None,
            models: Vec::new(),
            offload_plans: HashMap::new(),
            active_model_id: None,
            hardware: None,
            llama_binary_input: settings.llama_binary_path.clone(),
            remote_backend_input: RemoteBackendOption(BackendKind::Ollama),
            remote_url_input: settings.ollama_url.clone(),
            remote_api_key_input: String::new(),
            remote_model_id_input: String::new(),
            hf_token_input: String::new(),
            default_models_dir_input: settings.default_models_dir.clone(),
            hub: HubState::default(),
            server: ServerUiState::default(),
            studio: StudioUxState::default(),
            layout: LayoutState::default(),
            theme_mode: ThemeMode::default(),
            settings,
            composer_content: text_editor::Content::new(),
            active_stream: None,
            toast: None,
            last_copied_code: None,
            gguf_path_input: String::new(),
            gguf_name_input: String::new(),
            gguf_supports_reasoning: false,
            coordinator_tx: None,
            next_id_seq: 1,
        }
    }
}

impl AppState {
    pub fn boot() -> (Self, Task<UiMessage>) {
        let state = Self::default();
        theme::set_mode(state.theme_mode);
        (state, Task::none())
    }

    #[cfg(test)]
    pub fn with_command_channel(tx: mpsc::Sender<CoordinatorCommand>) -> Self {
        Self {
            coordinator_tx: Some(tx),
            ..Self::default()
        }
    }

    pub fn title(&self) -> String {
        match self.active_conversation() {
            Some(conv) if !conv.title.trim().is_empty() => format!("Yali — {}", conv.title),
            _ => "Yali — Local AI Studio".to_owned(),
        }
    }

    pub fn theme(&self) -> Theme {
        theme::app_theme(self.theme_mode)
    }

    pub fn subscription(&self) -> Subscription<UiMessage> {
        let keyboard_sub = keyboard::listen().filter_map(|event| match event {
            keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                ..
            } => {
                if matches!(key.as_ref(), Key::Named(Named::Escape)) {
                    Some(UiMessage::EscapePressed)
                } else if modifiers.command() || modifiers.control() {
                    shortcut_message(key.to_latin(physical_key), modifiers.shift())
                } else {
                    None
                }
            }
            _ => None,
        });
        let close_sub = iced::window::close_requests().map(|_| UiMessage::WindowCloseRequested);
        Subscription::batch([coordinator::subscription(), keyboard_sub, close_sub])
    }

    pub fn is_streaming(&self) -> bool {
        self.active_stream.is_some()
    }

    pub fn active_conversation(&self) -> Option<&Conversation> {
        let id = self.active_conversation_id.as_ref()?;
        self.conversations.iter().find(|c| &c.id == id)
    }

    pub fn visible_conversations(&self) -> Vec<&Conversation> {
        let query = self.search_query.trim();
        if query.is_empty() {
            return self.conversations.iter().collect();
        }
        if let Some(matched) = &self.fts_matched_ids {
            return self
                .conversations
                .iter()
                .filter(|c| matched.contains(&c.id))
                .collect();
        }
        let needle = query.to_ascii_lowercase();
        self.conversations
            .iter()
            .filter(|c| {
                c.title.to_ascii_lowercase().contains(&needle)
                    || c.messages.iter().any(|m| {
                        m.content.to_ascii_lowercase().contains(&needle)
                            || m.reasoning_content
                                .as_deref()
                                .is_some_and(|r| r.to_ascii_lowercase().contains(&needle))
                    })
            })
            .collect()
    }

    pub fn model_choices(&self) -> Vec<ModelChoice> {
        self.models
            .iter()
            .map(ModelChoice::from_descriptor)
            .collect()
    }

    pub fn selected_model_choice(&self) -> Option<ModelChoice> {
        let active_id = self.active_model_id.as_deref()?;
        self.models
            .iter()
            .find(|m| m.id == active_id)
            .map(ModelChoice::from_descriptor)
    }

    #[cfg(test)]
    pub fn set_prompt_text(&mut self, prompt: &str) {
        self.composer_content = text_editor::Content::with_text(prompt);
    }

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
            UiMessage::MarkdownLinkClicked(url) => {
                self.show_notice(format!("Copied link: {url}"));
                iced::clipboard::write(url)
            }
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

    pub fn toast_for_active_view(&self) -> Option<&Toast> {
        self.toast.as_ref().filter(|t| t.scope == self.active_view)
    }

    pub(crate) fn show_error(&mut self, msg: impl AsRef<str>) {
        self.toast = Some(Toast::new(ToastKind::Error, msg.as_ref(), self.active_view));
    }

    pub(crate) fn show_notice(&mut self, msg: impl AsRef<str>) {
        self.toast = Some(Toast::new(ToastKind::Info, msg.as_ref(), self.active_view));
    }

    pub(crate) fn clear_toast(&mut self) {
        self.toast = None;
    }

    pub(crate) fn dispatch(&self, cmd: CoordinatorCommand) {
        if let Some(tx) = &self.coordinator_tx {
            let _ = tx.try_send(cmd);
        }
    }

    pub(crate) fn allocate_request_seq(&mut self) -> u64 {
        let seq = self.next_id_seq;
        self.next_id_seq = self.next_id_seq.saturating_add(1);
        seq
    }

    pub(crate) fn next_unique_token(&mut self, prefix: &str) -> String {
        let seq = self.allocate_request_seq();
        let now = now_unix_ms();
        format!("{prefix}-{now}-{seq}")
    }
}

pub(crate) fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0_i64, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}
