use std::fmt;
use std::path::{Path, PathBuf};

use yali_core::{BackendKind, HubSortOrder, ModelDescriptor, SamplingProfile, SystemPromptPreset};

pub use crate::settings_types::StudioSettings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveView {
    Chat,
    ModelSearch,
    Library,
    Server,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub id: u64,
    pub kind: ToastKind,
    pub message: String,
    pub scope: ActiveView,
}

impl Toast {
    pub fn new(id: u64, kind: ToastKind, raw_message: &str, scope: ActiveView) -> Self {
        let compact = raw_message.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut message: String = compact.chars().take(180).collect();
        if compact.chars().count() > 180 {
            message.push('…');
        }
        Self {
            id,
            kind,
            message,
            scope,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilePickerTarget {
    GgufModel,
    GgufMmproj,
    ModelMmproj { model_id: String },
    ModelsDirectory,
    ScanModelsFolder,
    LlamaBinary,
    ChatAttachment { allow_images: bool },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LibraryTab {
    #[default]
    Installed,
    Downloads,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HubSortOption(pub HubSortOrder);

impl HubSortOption {
    pub const ALL: [Self; 4] = [
        Self(HubSortOrder::Trending),
        Self(HubSortOrder::MostDownloads),
        Self(HubSortOrder::MostLikes),
        Self(HubSortOrder::RecentlyUpdated),
    ];
}

impl fmt::Display for HubSortOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            HubSortOrder::Trending => f.write_str("Trending"),
            HubSortOrder::MostDownloads => f.write_str("Most Downloads"),
            HubSortOrder::MostLikes => f.write_str("Most Likes"),
            HubSortOrder::RecentlyUpdated => f.write_str("Recently Updated"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelChoice {
    pub id: String,
    pub label: String,
}

impl ModelChoice {
    pub fn from_descriptor(model: &ModelDescriptor) -> Self {
        let tag = match model.backend {
            BackendKind::LlamaServerLocal => "GGUF",
            BackendKind::Ollama => "Ollama",
            BackendKind::OpenAiCompatible => "OpenAI",
        };
        let vision_suffix = if model.is_vision_capable() {
            " · Vision"
        } else {
            ""
        };
        Self {
            id: model.id.clone(),
            label: format!("[{tag}{vision_suffix}] {}", model.display_name),
        }
    }
}

impl fmt::Display for ModelChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SamplingChoice {
    Profile(SamplingProfile),
    Custom,
}

impl fmt::Display for SamplingChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Profile(p) => f.write_str(&p.name),
            Self::Custom => f.write_str("Custom"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptPresetChoice {
    None,
    Preset(SystemPromptPreset),
}

impl fmt::Display for PromptPresetChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str("None / Custom"),
            Self::Preset(p) => f.write_str(&p.name),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteBackendOption(pub BackendKind);

impl RemoteBackendOption {
    pub const ALL: [Self; 2] = [
        Self(BackendKind::Ollama),
        Self(BackendKind::OpenAiCompatible),
    ];
}

impl fmt::Display for RemoteBackendOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            BackendKind::Ollama => f.write_str("Ollama"),
            BackendKind::OpenAiCompatible => f.write_str("OpenAI-Compatible"),
            BackendKind::LlamaServerLocal => f.write_str("Local GGUF"),
        }
    }
}

pub(crate) fn resolve_yali_data_dir() -> Option<PathBuf> {
    resolve_yali_data_dir_with(
        cfg!(target_os = "windows"),
        cfg!(target_os = "macos"),
        |k| std::env::var(k).ok(),
    )
}

pub(crate) fn resolve_yali_data_dir_with(
    is_windows: bool,
    is_macos: bool,
    get_env: impl Fn(&str) -> Option<String>,
) -> Option<PathBuf> {
    let env = |k: &str| get_env(k).filter(|v| !v.trim().is_empty());
    if let Some(xdg) = env("XDG_DATA_HOME") {
        return Some(Path::new(&xdg).join("yali"));
    }
    if is_windows {
        if let Some(appdata) = env("LOCALAPPDATA") {
            return Some(Path::new(&appdata).join("yali"));
        }
        if let Some(profile) = env("USERPROFILE") {
            return Some(
                Path::new(&profile)
                    .join("AppData")
                    .join("Local")
                    .join("yali"),
            );
        }
    }
    let home = env("HOME")?;
    if is_macos {
        Some(
            Path::new(&home)
                .join("Library")
                .join("Application Support")
                .join("yali"),
        )
    } else {
        Some(Path::new(&home).join(".local").join("share").join("yali"))
    }
}

pub fn default_models_dir() -> String {
    if let Ok(override_dir) = std::env::var("YALI_MODELS_DIR")
        && !override_dir.trim().is_empty()
    {
        return override_dir;
    }
    resolve_yali_data_dir().map_or_else(
        || "./models".to_owned(),
        |root| root.join("models").to_string_lossy().into_owned(),
    )
}

pub fn format_bytes_gib(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes >= 512 * 1024 * 1024 {
        format!("{:.1} GiB", bytes as f64 / GIB)
    } else {
        format!("{:.0} MiB", bytes as f64 / MIB)
    }
}
