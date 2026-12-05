use std::fmt;
use std::path::Path;

use iced::widget::{markdown, text_editor};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use yali_core::{
    ApiRequestLog, ApiServerStatus, AppCommand, BackendKind, ChatMessage, Conversation,
    ConversationId, DEFAULT_API_SERVER_PORT, DownloadId, DownloadJob, EngineBackend,
    EngineInstallProgress, HardwareProfile, HubModelDetails, HubModelSummary, HubSearchQuery,
    HubSortOrder, InferenceRequest, MessageId, ModelCapability, ModelDescriptor, OffloadPlan,
    QuantOption, StreamEvent,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveView {
    Chat,
    ModelSearch,
    Library,
    Server,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryTab {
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
        Self {
            id: model.id.clone(),
            label: format!("[{tag}] {}", model.display_name),
        }
    }
}

impl fmt::Display for ModelChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioSettings {
    pub llama_binary_path: String,
    pub ollama_url: String,
    pub openai_url: String,
    pub openai_api_key: Option<String>,
    pub active_model_id: Option<String>,
    #[serde(default = "default_models_dir")]
    pub default_models_dir: String,
    #[serde(default = "default_api_port")]
    pub api_server_port: u16,
    #[serde(default = "default_enable_cors")]
    pub api_server_cors: bool,
    #[serde(default)]
    pub api_server_key: Option<String>,
}

const fn default_api_port() -> u16 {
    DEFAULT_API_SERVER_PORT
}

const fn default_enable_cors() -> bool {
    true
}

impl Default for StudioSettings {
    fn default() -> Self {
        Self {
            llama_binary_path: "llama-server".to_owned(),
            ollama_url: "http://127.0.0.1:11434".to_owned(),
            openai_url: "https://api.openai.com/v1".to_owned(),
            openai_api_key: None,
            active_model_id: None,
            default_models_dir: default_models_dir(),
            api_server_port: DEFAULT_API_SERVER_PORT,
            api_server_cors: true,
            api_server_key: None,
        }
    }
}

pub fn default_models_dir() -> String {
    if let Ok(override_dir) = std::env::var("YALI_MODELS_DIR")
        && !override_dir.trim().is_empty()
    {
        return override_dir;
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        return Path::new(&xdg)
            .join("yali")
            .join("models")
            .to_string_lossy()
            .into_owned();
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        let base = if cfg!(target_os = "macos") {
            Path::new(&home).join("Library/Application Support/yali/models")
        } else {
            Path::new(&home).join(".local/share/yali/models")
        };
        return base.to_string_lossy().into_owned();
    }
    "./models".to_owned()
}

#[derive(Debug, Clone)]
pub struct BootstrapSnapshot {
    pub conversations: Vec<Conversation>,
    pub models: Vec<ModelDescriptor>,
    pub offload_plans: Vec<(String, OffloadPlan)>,
    pub hardware: Option<HardwareProfile>,
    pub settings: StudioSettings,
    pub downloads: Vec<DownloadJob>,
    pub hf_token: Option<String>,
    pub llama_binary_available: bool,
}

#[derive(Debug, Clone)]
pub enum CoordinatorCommand {
    Core(AppCommand),
    SaveConversation(Conversation),
    PersistMessage(ChatMessage),
    SearchConversations {
        query: String,
    },
    RegisterGguf {
        path: String,
        display_name: Option<String>,
        supports_reasoning: bool,
        context_length: u32,
    },
    SaveRemoteEndpoint {
        backend: BackendKind,
        base_url: String,
        api_key: Option<String>,
        explicit_model_id: Option<String>,
    },
    DeleteModel {
        model_id: String,
    },
    SaveOffloadPlan {
        model_id: String,
        plan: OffloadPlan,
    },
    SaveLlamaBinaryPath {
        binary_path: String,
    },
    SaveActiveModel {
        model_id: Option<String>,
    },
    StartChatStream {
        conversation: Box<Conversation>,
        request: Box<InferenceRequest>,
    },
    StartHubDownload {
        download_id: DownloadId,
        summary: Box<HubModelSummary>,
        option: Box<QuantOption>,
    },
    SaveHubSettings {
        hf_token: Option<String>,
        default_models_dir: String,
    },
}

#[derive(Debug, Clone)]
pub enum CoordinatorEvent {
    Ready(mpsc::Sender<CoordinatorCommand>),
    Bootstrapped(Box<BootstrapSnapshot>),
    HardwareUpdated(HardwareProfile),
    ModelsUpdated {
        models: Vec<ModelDescriptor>,
        offload_plans: Vec<(String, OffloadPlan)>,
        notice: Option<String>,
    },
    ModelRegistered {
        model: ModelDescriptor,
        offload_plan: Option<OffloadPlan>,
        notice: String,
    },
    SearchCompleted {
        query: String,
        matching_ids: Vec<ConversationId>,
    },
    SettingsSaved {
        settings: StudioSettings,
        llama_binary_available: bool,
        notice: String,
    },
    EngineInstallUpdated(EngineInstallProgress),
    ApiServerStatusChanged {
        status: ApiServerStatus,
        notice: Option<String>,
    },
    ApiRequestLogged(ApiRequestLog),
    HubSearchResults {
        query: HubSearchQuery,
        results: Vec<HubModelSummary>,
    },
    HubModelDetailsLoaded(Box<HubModelDetails>),
    DownloadUpdated(Box<DownloadJob>),
    HubSettingsSaved {
        hf_token_configured: bool,
        default_models_dir: String,
        notice: String,
    },
    Error(String),
}

#[derive(Debug, Clone)]
pub enum UiMessage {
    SwitchView(ActiveView),
    SelectLibraryTab(LibraryTab),
    NewChat,
    SelectConversation(ConversationId),
    DeleteConversation(ConversationId),
    SearchChanged(String),
    ProbeHardware,
    DismissBanner,
    ToggleReasoning(MessageId),
    CopyCode(String),
    MarkdownLinkClicked(markdown::Uri),
    ComposerAction(text_editor::Action),
    SubmitPrompt,
    CancelStream,
    SelectActiveModel(ModelChoice),
    GgufPathInputChanged(String),
    GgufNameInputChanged(String),
    GgufReasoningToggled(bool),
    RegisterGgufModel,
    ModelGpuLayersChanged {
        model_id: String,
        n_gpu_layers: u32,
    },
    CommitModelGpuLayers(String),
    LlamaBinaryInputChanged(String),
    SaveLlamaBinaryPath,
    RemoteBackendSelected(RemoteBackendOption),
    RemoteUrlInputChanged(String),
    RemoteApiKeyInputChanged(String),
    RemoteModelIdInputChanged(String),
    SaveRemoteEndpoint,
    RefreshBackendModels(BackendKind),
    UseModelInChat(String),
    DeleteModel(String),
    HubSearchQueryChanged(String),
    HubSearchDebounceFired(u64),
    HubSearchSubmit,
    HubFitsDeviceToggled(bool),
    HubCapabilityToggled(ModelCapability),
    HubSortChanged(HubSortOption),
    HubClearFilters,
    HubSelectModel(String),
    HubSelectQuant(String),
    HubCopyRepoId(String),
    HubStartDownload {
        repo_id: String,
        quant_label: String,
    },
    ToggleDownloadDrawer,
    PauseDownload(DownloadId),
    ResumeDownload(DownloadId),
    CancelDownload(DownloadId),
    OpenDownloadedInChat(String),
    HfTokenInputChanged(String),
    DefaultModelsDirInputChanged(String),
    SaveHubSettings,
    ClearHfToken,
    EngineBackendSelected(EngineBackend),
    InstallEngine,
    ServerPortInputChanged(String),
    ServerApiKeyInputChanged(String),
    ServerCorsToggled(bool),
    ToggleApiServer,
    CopyServerEndpoint,
    ClearServerLogs,
    Coordinator(CoordinatorEvent),
    Stream(StreamEvent),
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
