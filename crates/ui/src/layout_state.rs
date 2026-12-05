use yali_core::{BackendKind, ModelDescriptor};

use crate::message::{ActiveView, CoordinatorCommand, UiMessage};
use crate::state::AppState;

#[derive(Debug, Clone, Default)]
pub struct LayoutState {
    pub sidebar_collapsed: bool,
    pub inspector_open: bool,
    pub model_switcher_open: bool,
    pub ejected_model_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarContext {
    Chats,
    SearchFilters,
    LibraryTabs,
    ServerStatus,
    SettingsInfo,
}

impl SidebarContext {
    pub fn for_view(view: ActiveView) -> Self {
        match view {
            ActiveView::Chat => Self::Chats,
            ActiveView::ModelSearch => Self::SearchFilters,
            ActiveView::Library => Self::LibraryTabs,
            ActiveView::Server => Self::ServerStatus,
            ActiveView::Settings => Self::SettingsInfo,
        }
    }
}

pub(crate) fn shortcut_message(key: Option<char>) -> Option<UiMessage> {
    match key? {
        'n' => Some(UiMessage::NewChat),
        'b' => Some(UiMessage::ToggleSidebar),
        'l' => Some(UiMessage::ToggleModelSwitcher),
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
    pub fn sidebar_context(&self) -> SidebarContext {
        SidebarContext::for_view(self.active_view)
    }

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

    pub(crate) fn handle_layout_message(&mut self, msg: UiMessage) -> bool {
        match msg {
            UiMessage::ToggleSidebar => {
                self.layout.sidebar_collapsed = !self.layout.sidebar_collapsed;
            }
            UiMessage::ToggleInspector => {
                self.layout.inspector_open = !self.layout.inspector_open;
            }
            UiMessage::ToggleModelSwitcher => self.toggle_model_switcher(),
            UiMessage::CloseModelSwitcher => self.layout.model_switcher_open = false,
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
