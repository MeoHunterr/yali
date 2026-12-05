use std::collections::{HashMap, HashSet};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use iced::keyboard::{self, Key, key::Named};
use iced::widget::{markdown, text_editor};
use iced::{Subscription, Task, Theme};
use tokio::sync::mpsc;
use yali_core::{
    AppCommand, BackendKind, ChatMessage, Conversation, ConversationId, HardwareProfile, MessageId,
    ModelDescriptor, OffloadPlan, RequestId,
};

use crate::coordinator;
use crate::hub_state::HubState;
use crate::message::{
    ActiveView, CoordinatorCommand, ModelChoice, RemoteBackendOption, StudioSettings, UiMessage,
};
use crate::server_state::ServerUiState;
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
    pub error_banner: Option<String>,
    pub status_notice: Option<String>,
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
            settings,
            composer_content: text_editor::Content::new(),
            active_stream: None,
            error_banner: None,
            status_notice: None,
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
        (Self::default(), Task::none())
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
        theme::studio_theme()
    }

    pub fn subscription(&self) -> Subscription<UiMessage> {
        let keyboard_sub = keyboard::listen().filter_map(|event| match event {
            keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                ..
            } => {
                if (modifiers.command() || modifiers.control())
                    && key.to_latin(physical_key) == Some('n')
                {
                    Some(UiMessage::NewChat)
                } else if matches!(key.as_ref(), Key::Named(Named::Escape)) {
                    Some(UiMessage::CancelStream)
                } else {
                    None
                }
            }
            _ => None,
        });
        Subscription::batch([coordinator::subscription(), keyboard_sub])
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
            UiMessage::CopyServerEndpoint => self.copy_server_endpoint(),
            UiMessage::MarkdownLinkClicked(url) => {
                self.status_notice = Some(format!("Copied link: {url}"));
                iced::clipboard::write(url)
            }
            UiMessage::ComposerAction(action) => {
                self.composer_content.perform(action);
                Task::none()
            }
            UiMessage::SubmitPrompt => {
                self.submit_prompt();
                Task::none()
            }
            UiMessage::CancelStream => {
                self.cancel_active_stream();
                Task::none()
            }
            UiMessage::SelectActiveModel(choice) => {
                self.apply_active_model(choice.id);
                Task::none()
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
            UiMessage::DismissBanner => {
                self.error_banner = None;
                self.status_notice = None;
            }
            UiMessage::ToggleReasoning(msg_id) => {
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
            UiMessage::GgufPathInputChanged(v) => self.gguf_path_input = v,
            UiMessage::GgufNameInputChanged(v) => self.gguf_name_input = v,
            UiMessage::GgufReasoningToggled(v) => self.gguf_supports_reasoning = v,
            UiMessage::RegisterGgufModel => self.register_gguf_model(),
            UiMessage::ModelGpuLayersChanged {
                model_id,
                n_gpu_layers,
            } => self.update_offload_layers(&model_id, n_gpu_layers),
            UiMessage::CommitModelGpuLayers(model_id) => {
                if let Some(plan) = self.offload_plans.get(&model_id).copied() {
                    self.dispatch(CoordinatorCommand::SaveOffloadPlan { model_id, plan });
                }
            }
            UiMessage::LlamaBinaryInputChanged(v) => self.llama_binary_input = v,
            UiMessage::SaveLlamaBinaryPath => {
                let trimmed = self.llama_binary_input.trim().to_owned();
                if !trimmed.is_empty() {
                    self.settings.llama_binary_path.clone_from(&trimmed);
                    self.dispatch(CoordinatorCommand::SaveLlamaBinaryPath {
                        binary_path: trimmed,
                    });
                }
            }
            UiMessage::RemoteBackendSelected(opt) => self.select_remote_backend(opt),
            UiMessage::RemoteUrlInputChanged(v) => self.remote_url_input = v,
            UiMessage::RemoteApiKeyInputChanged(v) => self.remote_api_key_input = v,
            UiMessage::RemoteModelIdInputChanged(v) => self.remote_model_id_input = v,
            UiMessage::SaveRemoteEndpoint => self.save_remote_endpoint(),
            UiMessage::RefreshBackendModels(kind) => {
                self.dispatch(CoordinatorCommand::Core(AppCommand::RefreshModels {
                    backend: kind,
                }));
            }
            UiMessage::UseModelInChat(model_id) => {
                self.apply_active_model(model_id);
                self.active_view = ActiveView::Chat;
            }
            UiMessage::DeleteModel(model_id) => self.remove_model(model_id),
            UiMessage::Coordinator(ev) => self.handle_coordinator_event(ev),
            UiMessage::Stream(ev) => self.handle_stream_event(ev),
            other => {
                let _ = self.handle_hub_task_message(other);
            }
        }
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
