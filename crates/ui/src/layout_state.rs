use yali_core::{AppCommand, BackendKind, ModelDescriptor, ThemeMode};

use crate::message::{ActiveView, CoordinatorCommand, UiMessage};
use crate::state::AppState;
use crate::theme;

#[derive(Debug, Clone)]
pub struct LayoutState {
    pub conversations_open: bool,
    pub inspector_open: bool,
    pub model_switcher_open: bool,
    pub ejected_model_id: Option<String>,
    pub chat_pinned_to_bottom: bool,
}

impl Default for LayoutState {
    fn default() -> Self {
        Self {
            conversations_open: true,
            inspector_open: false,
            model_switcher_open: false,
            ejected_model_id: None,
            chat_pinned_to_bottom: true,
        }
    }
}

pub const NAV_TABS: [ActiveView; 4] = [
    ActiveView::Chat,
    ActiveView::ModelSearch,
    ActiveView::Library,
    ActiveView::Server,
];

pub(crate) fn shortcut_message(key: Option<char>) -> Option<UiMessage> {
    match key? {
        'n' => Some(UiMessage::NewChat),
        'b' => Some(UiMessage::ToggleConversations),
        'l' => Some(UiMessage::ToggleModelSwitcher),
        'i' => Some(UiMessage::ToggleInspector),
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

impl AppState {
    pub fn active_model(&self) -> Option<&ModelDescriptor> {
        let id = self.active_model_id.as_deref()?;
        self.models.iter().find(|m| m.id == id)
    }

    pub fn reloadable_model(&self) -> Option<&ModelDescriptor> {
        if self.active_model_id.is_some() {
            return None;
        }
        let id = self.layout.ejected_model_id.as_deref()?;
        self.models.iter().find(|m| m.id == id)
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
            UiMessage::ToggleModelSwitcher => self.toggle_model_switcher(),
            UiMessage::CloseModelSwitcher => self.layout.model_switcher_open = false,
            UiMessage::ChatFeedScrolled { pinned_to_bottom } => {
                self.layout.chat_pinned_to_bottom = pinned_to_bottom;
            }
            UiMessage::EjectModel => self.eject_active_model(),
            UiMessage::ReloadLastModel => {
                if let Some(id) = self.reloadable_model().map(|m| m.id.clone()) {
                    self.apply_active_model(id);
                }
            }
            UiMessage::EscapePressed => {
                if self.layout.model_switcher_open {
                    self.layout.model_switcher_open = false;
                } else {
                    self.cancel_active_stream();
                }
            }
            _ => return false,
        }
        true
    }

    fn toggle_model_switcher(&mut self) {
        if self.active_view != ActiveView::Chat {
            self.switch_view(ActiveView::Chat);
            self.layout.model_switcher_open = true;
            return;
        }
        self.layout.model_switcher_open = !self.layout.model_switcher_open;
    }

    fn eject_active_model(&mut self) {
        let Some(previous) = self.active_model_id.take() else {
            return;
        };
        self.layout.ejected_model_id = Some(previous);
        self.layout.model_switcher_open = false;
        self.settings.active_model_id = None;
        self.dispatch(CoordinatorCommand::SaveActiveModel { model_id: None });
    }
}
