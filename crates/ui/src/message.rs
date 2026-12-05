use std::fmt;

use iced::widget::{markdown, text_editor};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use yali_core::{
    AppCommand, BackendKind, ChatMessage, Conversation, ConversationId, HardwareProfile,
    InferenceRequest, MessageId, ModelDescriptor, OffloadPlan, StreamEvent,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveView {
    Chat,
    Models,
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
}

impl Default for StudioSettings {
    fn default() -> Self {
        Self {
            llama_binary_path: "llama-server".to_owned(),
            ollama_url: "http://127.0.0.1:11434".to_owned(),
            openai_url: "https://api.openai.com/v1".to_owned(),
            openai_api_key: None,
            active_model_id: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BootstrapSnapshot {
    pub conversations: Vec<Conversation>,
    pub models: Vec<ModelDescriptor>,
    pub offload_plans: Vec<(String, OffloadPlan)>,
    pub hardware: Option<HardwareProfile>,
    pub settings: StudioSettings,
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
}

#[derive(Debug, Clone)]
pub enum CoordinatorEvent {
    Ready(mpsc::Sender<CoordinatorCommand>),
    Bootstrapped(BootstrapSnapshot),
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
        notice: String,
    },
    Error(String),
}

#[derive(Debug, Clone)]
pub enum UiMessage {
    SwitchView(ActiveView),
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
    ModelGpuLayersChanged { model_id: String, n_gpu_layers: u32 },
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
