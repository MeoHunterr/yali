use std::collections::{HashMap, HashSet};
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use iced::keyboard::{self, Key, key::Named};
use iced::widget::text_editor;
use iced::{Subscription, Task, Theme};
use tokio::sync::mpsc;
use yali_core::{
    BackendKind, Conversation, ConversationId, HardwareProfile, MessageId, ModelDescriptor,
    OffloadPlan, ThemeMode,
};

pub use crate::chat_types::{ActiveStream, MessageEntry, PendingConfirm};
use crate::coordinator;
use crate::hub_state::HubState;
use crate::layout_state::LayoutState;
use crate::message::{
    ActiveView, CoordinatorCommand, ModelChoice, RemoteBackendOption, StudioSettings, Toast,
    ToastKind, UiMessage,
};
use crate::preload_state::PreloadState;
use crate::server_state::ServerUiState;
use crate::settings_state::SettingsUiState;
use crate::studio_state::StudioUxState;
use crate::theme;

pub struct AppState {
    pub active_view: ActiveView,
    pub conversations: Vec<Conversation>,
    pub active_conversation_id: Option<ConversationId>,
    pub active_entries: Vec<MessageEntry>,
    pub search_query: String,
    pub fts_matched_ids: Option<HashSet<ConversationId>>,
    pub models: Vec<ModelDescriptor>,
    pub offload_plans: HashMap<String, OffloadPlan>,
    pub mmproj_sizes: HashMap<String, u64>,
    pub active_model_id: Option<String>,
    pub hardware: Option<HardwareProfile>,
    pub settings: StudioSettings,
    pub composer_content: text_editor::Content,
    pub composer_has_text: bool,
    pub composer_draft_tokens: u32,
    pub active_stream: Option<ActiveStream>,
    pub toast: Option<Toast>,
    pub storage_warning: Option<String>,
    pub pending_confirm: Option<PendingConfirm>,
    pub last_copied_code: Option<(MessageId, usize)>,
    pub gguf_path_input: String,
    pub gguf_name_input: String,
    pub gguf_supports_reasoning: bool,
    pub pending_open_gguf: Option<String>,
    pub llama_binary_input: String,
    pub remote_backend_input: RemoteBackendOption,
    pub remote_url_input: String,
    pub remote_api_key_input: String,
    pub remote_model_id_input: String,
    pub hf_token_input: String,
    pub default_models_dir_input: String,
    pub hub: HubState,
    pub server: ServerUiState,
    pub settings_ui: SettingsUiState,
    pub studio: StudioUxState,
    pub layout: LayoutState,
    pub preload: PreloadState,
    pub theme_mode: ThemeMode,
    pub(crate) coordinator_tx: Option<mpsc::UnboundedSender<CoordinatorCommand>>,
    next_id_seq: u64,
    toast_seq: u64,
}

impl fmt::Debug for AppState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let remote_key = (!self.remote_api_key_input.is_empty()).then_some("<redacted>");
        let hf_key = (!self.hf_token_input.is_empty()).then_some("<redacted>");
        f.debug_struct("AppState")
            .field("active_view", &self.active_view)
            .field("active_conversation_id", &self.active_conversation_id)
            .field("active_model_id", &self.active_model_id)
            .field("settings", &self.settings)
            .field("remote_api_key_input", &remote_key)
            .field("hf_token_input", &hf_key)
            .field("server", &self.server)
            .finish()
    }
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
            mmproj_sizes: HashMap::new(),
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
            settings_ui: SettingsUiState::default(),
            studio: StudioUxState::default(),
            layout: LayoutState::default(),
            preload: PreloadState::default(),
            theme_mode: ThemeMode::default(),
            settings,
            composer_content: text_editor::Content::new(),
            composer_has_text: false,
            composer_draft_tokens: 0,
            active_stream: None,
            toast: None,
            storage_warning: None,
            pending_confirm: None,
            last_copied_code: None,
            gguf_path_input: String::new(),
            gguf_name_input: String::new(),
            gguf_supports_reasoning: false,
            pending_open_gguf: None,
            coordinator_tx: None,
            next_id_seq: 1,
            toast_seq: 0,
        }
    }
}

impl AppState {
    pub fn boot() -> (Self, Task<UiMessage>) {
        let state = Self::default();
        theme::set_mode(state.theme_mode);
        (state, Task::none())
    }

    pub fn set_pending_open_gguf(&mut self, path: String) {
        self.active_view = ActiveView::Library;
        self.gguf_path_input.clone_from(&path);
        self.pending_open_gguf = Some(path);
    }

    #[cfg(test)]
    pub fn with_command_channel(tx: mpsc::UnboundedSender<CoordinatorCommand>) -> Self {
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
                } else if (modifiers.command() || modifiers.control()) && !modifiers.alt() {
                    key.to_latin(physical_key)
                        .map(|ch| UiMessage::GlobalShortcut {
                            key: ch,
                            shift: modifiers.shift(),
                        })
                } else {
                    None
                }
            }
            _ => None,
        });
        let close_sub = iced::window::close_requests().map(|_| UiMessage::WindowCloseRequested);
        let drop_sub = iced::event::listen_with(|event, _status, _id| match event {
            iced::Event::Window(iced::window::Event::FileDropped(path)) => {
                Some(UiMessage::FileDropped(path))
            }
            _ => None,
        });
        let pulse_sub = if self.layout.loading_model.is_some() {
            iced::time::every(std::time::Duration::from_millis(450))
                .map(|_| UiMessage::LoadingPulseTick)
        } else {
            Subscription::none()
        };
        Subscription::batch([
            coordinator::subscription(),
            keyboard_sub,
            close_sub,
            drop_sub,
            pulse_sub,
        ])
    }

    pub fn is_streaming(&self) -> bool {
        self.active_stream.is_some()
    }

    pub fn has_blocking_overlay(&self) -> bool {
        self.layout.model_switcher_open || self.hub.download_drawer_open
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
        let needle = yali_storage::normalize_search_text(query);
        self.conversations
            .iter()
            .filter(|c| {
                yali_storage::normalize_search_text(&c.title).contains(&needle)
                    || c.messages.iter().any(|m| {
                        yali_storage::normalize_search_text(&m.content).contains(&needle)
                            || m.reasoning_content.as_deref().is_some_and(|r| {
                                yali_storage::normalize_search_text(r).contains(&needle)
                            })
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

    pub(crate) fn refresh_composer_metrics(&mut self) {
        let mut trimmed_bytes: usize = 0;
        let mut started = false;
        let mut trailing_ws_bytes: usize = 0;
        for line in self.composer_content.lines() {
            let s = line.text.as_ref();
            if !started {
                let start = s.trim_start();
                if start.is_empty() {
                    continue;
                }
                started = true;
                let both = start.trim_end();
                trimmed_bytes = trimmed_bytes.saturating_add(both.len());
                trailing_ws_bytes = start.len().saturating_sub(both.len());
            } else {
                let nl = line.ending.as_str().len().max(1);
                let end = s.trim_end();
                if end.is_empty() {
                    trailing_ws_bytes = trailing_ws_bytes.saturating_add(nl + s.len());
                } else {
                    trimmed_bytes = trimmed_bytes
                        .saturating_add(trailing_ws_bytes)
                        .saturating_add(nl)
                        .saturating_add(end.len());
                    trailing_ws_bytes = s.len().saturating_sub(end.len());
                }
            }
        }
        self.composer_has_text = trimmed_bytes > 0;
        self.composer_draft_tokens = if trimmed_bytes == 0 {
            0
        } else {
            u32::try_from(trimmed_bytes.div_ceil(4).max(1)).unwrap_or(u32::MAX)
        };
    }

    #[cfg(test)]
    pub fn set_prompt_text(&mut self, prompt: &str) {
        self.composer_content = text_editor::Content::with_text(prompt);
        self.refresh_composer_metrics();
    }

    pub fn toast_for_active_view(&self) -> Option<&Toast> {
        self.toast.as_ref().filter(|t| t.scope == self.active_view)
    }

    pub(crate) fn show_error(&mut self, msg: impl AsRef<str>) {
        self.toast_seq = self.toast_seq.saturating_add(1);
        self.toast = Some(Toast::new(
            self.toast_seq,
            ToastKind::Error,
            msg.as_ref(),
            self.active_view,
        ));
    }

    pub(crate) fn show_notice(&mut self, msg: impl AsRef<str>) {
        self.toast_seq = self.toast_seq.saturating_add(1);
        self.toast = Some(Toast::new(
            self.toast_seq,
            ToastKind::Info,
            msg.as_ref(),
            self.active_view,
        ));
    }

    pub(crate) fn clear_toast(&mut self) {
        self.toast = None;
    }

    pub(crate) fn dispatch(&self, cmd: CoordinatorCommand) {
        if let Some(tx) = &self.coordinator_tx {
            let _ = tx.send(cmd);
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
