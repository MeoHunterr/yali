use std::time::Duration;

use iced::Task;
use yali_core::{AppCommand, BackendKind, MessageId, ModelDescriptor, ThemeMode};

use crate::message::{ActiveView, CoordinatorCommand, UiMessage};
use crate::state::AppState;
use crate::theme;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadingModelState {
    pub model_id: String,
    pub display_name: String,
    pub load_seq: u64,
    pub pulse_phase: u8,
}

#[derive(Debug, Clone)]
pub struct LayoutState {
    pub conversations_open: bool,
    pub inspector_open: bool,
    pub model_switcher_open: bool,
    pub runtime_panel_expanded: bool,
    pub import_gguf_open: bool,
    pub ejected_model_id: Option<String>,
    pub chat_pinned_to_bottom: bool,
    pub show_scroll_to_bottom: bool,
    pub hovered_message_id: Option<MessageId>,
    pub loading_model: Option<LoadingModelState>,
}

impl Default for LayoutState {
    fn default() -> Self {
        Self {
            conversations_open: true,
            inspector_open: false,
            model_switcher_open: false,
            runtime_panel_expanded: false,
            import_gguf_open: false,
            ejected_model_id: None,
            chat_pinned_to_bottom: true,
            show_scroll_to_bottom: false,
            hovered_message_id: None,
            loading_model: None,
        }
    }
}

pub const NAV_TABS: [ActiveView; 4] = [
    ActiveView::Chat,
    ActiveView::ModelSearch,
    ActiveView::Library,
    ActiveView::Server,
];

pub(crate) fn unfocus_all() -> Task<UiMessage> {
    // iced 0.14 gates `focusable::unfocus()` behind the `advanced` feature, while `operation::focus`
    // calls `state.unfocus()` on every widget whose Id does not match the target.
    iced::widget::operation::focus(iced::widget::Id::unique())
}

pub(crate) fn shortcut_message(
    key: Option<char>,
    shift: bool,
    active_view: ActiveView,
) -> Option<UiMessage> {
    let ch = key?.to_ascii_lowercase();
    if shift {
        return match ch {
            'e' => Some(UiMessage::EjectModel),
            _ => None,
        };
    }
    match ch {
        'n' => Some(UiMessage::NewChat),
        'b' if active_view == ActiveView::Chat => Some(UiMessage::ToggleConversations),
        'l' if active_view == ActiveView::Chat => Some(UiMessage::ToggleModelSwitcher),
        'r' if active_view == ActiveView::Chat => Some(UiMessage::ReloadLastModel),
        'i' if active_view == ActiveView::Chat => Some(UiMessage::ToggleInspector),
        _ => None,
    }
}

pub fn model_badge(model: &ModelDescriptor) -> String {
    match (&model.gguf, model.backend) {
        (Some(gguf), _) if !gguf.quantization.trim().is_empty() => gguf.quantization.clone(),
        (_, BackendKind::LlamaServerLocal) => "GGUF".to_owned(),
        (_, BackendKind::Ollama) => "Ollama".to_owned(),
        (_, BackendKind::OpenAiCompatible) => "OpenAI".to_owned(),
    }
}

pub fn format_model_attribution(model: &ModelDescriptor) -> String {
    let base = model.display_name.trim();
    let name = if base.is_empty() {
        model.id.as_str()
    } else {
        base
    };
    if let Some(gguf) = &model.gguf {
        let quant = gguf.quantization.trim();
        if !quant.is_empty()
            && !name
                .to_ascii_lowercase()
                .contains(&quant.to_ascii_lowercase())
        {
            return format!("{name} ({quant})");
        }
    }
    name.to_owned()
}

impl AppState {
    pub fn active_model(&self) -> Option<&ModelDescriptor> {
        let id = self.active_model_id.as_deref()?;
        self.models.iter().find(|m| m.id == id)
    }

    pub fn reloadable_model(&self) -> Option<&ModelDescriptor> {
        if self.active_model_id.is_some() {
            return None;
        }
        let id = self
            .layout
            .ejected_model_id
            .as_deref()
            .or(self.settings.last_used_model_id.as_deref())?;
        self.models.iter().find(|m| m.id == id)
    }

    pub(crate) fn request_window_close(&mut self) -> Task<UiMessage> {
        self.cancel_active_stream();
        let Some(tx) = &self.coordinator_tx else {
            return iced::exit();
        };
        if tx.send(CoordinatorCommand::ShutdownForExit).is_err() {
            return iced::exit();
        }
        Task::perform(
            async {
                tokio::time::sleep(Duration::from_secs(3)).await;
            },
            |()| UiMessage::ForceExit,
        )
    }

    pub(crate) fn apply_loaded_theme_mode(&mut self, mode: ThemeMode) {
        self.theme_mode = mode;
        theme::set_mode(mode);
    }

    fn change_theme_mode(&mut self, mode: ThemeMode) {
        self.apply_loaded_theme_mode(mode);
        self.dispatch(CoordinatorCommand::Core(AppCommand::SetThemeMode { mode }));
    }

    pub(crate) fn handle_layout_message(&mut self, msg: UiMessage) -> bool {
        match msg {
            UiMessage::ToggleConversations => {
                self.layout.conversations_open = !self.layout.conversations_open;
            }
            UiMessage::ToggleInspector => {
                self.layout.inspector_open = !self.layout.inspector_open;
            }
            UiMessage::ToggleTheme => self.change_theme_mode(self.theme_mode.toggle()),
            UiMessage::SetThemeMode(mode) => self.change_theme_mode(mode),
            UiMessage::CloseModelSwitcher => {
                self.layout.model_switcher_open = false;
                self.preload.clear();
            }
            UiMessage::CloseDownloadDrawer => self.hub.download_drawer_open = false,
            UiMessage::ToggleRuntimePanel => {
                self.layout.runtime_panel_expanded = !self.layout.runtime_panel_expanded;
            }
            UiMessage::ToggleImportGguf => {
                self.layout.import_gguf_open = !self.layout.import_gguf_open;
            }
            UiMessage::HoverMessage(id) => {
                self.layout.hovered_message_id = Some(id);
            }
            UiMessage::UnhoverMessage(id) => {
                if self.layout.hovered_message_id.as_ref() == Some(&id) {
                    self.layout.hovered_message_id = None;
                }
            }
            UiMessage::LoadingPulseTick => {
                if let Some(loading) = self.layout.loading_model.as_mut() {
                    loading.pulse_phase = loading.pulse_phase.wrapping_add(1) % 3;
                }
            }
            UiMessage::ChatFeedScrolled {
                pinned_to_bottom,
                show_scroll_to_bottom,
            } => {
                self.layout.chat_pinned_to_bottom = pinned_to_bottom;
                self.layout.show_scroll_to_bottom = show_scroll_to_bottom;
            }
            UiMessage::EjectModel => self.eject_active_model(),
            UiMessage::ReloadLastModel => {
                if let Some(id) = self.reloadable_model().map(|m| m.id.clone()) {
                    self.apply_active_model(id);
                }
            }
            UiMessage::EscapePressed => self.handle_escape_pressed(),
            _ => return false,
        }
        true
    }

    fn handle_escape_pressed(&mut self) {
        if self.layout.model_switcher_open {
            self.layout.model_switcher_open = false;
            self.preload.clear();
        } else if self.hub.download_drawer_open {
            self.hub.download_drawer_open = false;
        } else if self.pending_confirm.is_some() {
            self.pending_confirm = None;
        } else if self.studio.editing_message_id.is_some() {
            self.studio.clear_edit_draft();
        } else if self.toast_for_active_view().is_some() {
            self.clear_toast();
        } else {
            self.cancel_active_stream();
        }
    }

    pub(crate) fn toggle_model_switcher(&mut self) {
        self.hub.download_drawer_open = false;
        if self.active_view != ActiveView::Chat {
            self.switch_view(ActiveView::Chat);
            self.layout.model_switcher_open = true;
            return;
        }
        self.layout.model_switcher_open = !self.layout.model_switcher_open;
        if !self.layout.model_switcher_open {
            self.preload.clear();
        }
    }

    fn eject_active_model(&mut self) {
        let Some(previous) = self.active_model_id.take() else {
            return;
        };
        if self.is_streaming() {
            self.cancel_active_stream();
        }
        self.layout.loading_model = None;
        self.layout.ejected_model_id = Some(previous.clone());
        self.settings.last_used_model_id = Some(previous);
        self.layout.model_switcher_open = false;
        self.preload.clear();
        self.settings.active_model_id = None;
        self.dispatch(CoordinatorCommand::Core(AppCommand::UnloadModel));
    }
}
