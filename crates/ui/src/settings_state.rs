use iced::widget::text_editor;
use yali_core::KvCacheQuant;

use crate::message_types::resolve_yali_data_dir;
use crate::settings_types::{
    ChatFontScale, ContextLengthPolicy, ImageDimensionLimit, MemoryGuardrailMode,
    MessageLayoutStyle, StudioSettings,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SettingsCategory {
    #[default]
    General,
    Appearance,
    ModelDefaults,
    Runtime,
    Hardware,
    Integrations,
}

impl SettingsCategory {
    pub const ALL: [Self; 6] = [
        Self::General,
        Self::Appearance,
        Self::ModelDefaults,
        Self::Runtime,
        Self::Hardware,
        Self::Integrations,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance & Chat",
            Self::ModelDefaults => "Model Defaults",
            Self::Runtime => "Runtime & TTL",
            Self::Hardware => "Hardware & Guardrails",
            Self::Integrations => "Integrations",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum UpdateCheckState {
    #[default]
    Idle,
    Checking,
    UpToDate {
        current: String,
    },
    UpdateAvailable {
        current: String,
        latest: String,
        url: String,
    },
    Failed(String),
}

pub const IDLE_TTL_PRESETS_MIN: [u32; 4] = [5, 15, 30, 60];
pub const DEFAULT_CTX_PRESETS: [u32; 5] = [2048, 4096, 8192, 16_384, 32_768];

#[derive(Clone)]
pub enum SettingsAction {
    SelectCategory(SettingsCategory),
    FilterChanged(String),
    ClearFilter,
    ResetDefaults,
    CheckForUpdates,
    CopyPath(String),
    OpenDirectory(String),
    SetAutoOpenDownloads(bool),
    SetAlwaysShowPreload(bool),
    SetConfirmBeforeDelete(bool),
    SetChatFontScale(ChatFontScale),
    SetMessageLayout(MessageLayoutStyle),
    SetExpandChatFullWidth(bool),
    SetAutoScroll(bool),
    SetExpandReasoningDefault(bool),
    SetAutoCollapseReasoning(bool),
    SetRenderMarkdownDefault(bool),
    SetShowMessageTelemetry(bool),
    SetContextLengthPolicy(ContextLengthPolicy),
    SelectDefaultCtxPreset(u32),
    DefaultCtxInputChanged(String),
    CommitDefaultCtxInput,
    DefaultSystemPromptAction(text_editor::Action),
    SaveDefaultSystemPrompt,
    DefaultTemperatureChanged(f32),
    DefaultTopPChanged(f32),
    DefaultMinPChanged(f32),
    CommitDefaultSampling,
    SetDefaultThinking(bool),
    SetMaxImageDimension(ImageDimensionLimit),
    SetIdleTtlEnabled(bool),
    SelectIdleTtlMinutes(u32),
    ToggleStderrPreview,
    RefreshStderrPreview,
    CpuThreadsInputChanged(String),
    CommitCpuThreads,
    SetCpuThreadsAuto,
    SetDefaultFlashAttention(bool),
    SetDefaultKvCacheQuant(KvCacheQuant),
    SetMemoryGuardrail(MemoryGuardrailMode),
    OllamaUrlInputChanged(String),
    SaveOllamaUrl,
    TestOllamaConnection,
    OpenAiUrlInputChanged(String),
    OpenAiKeyInputChanged(String),
    SaveOpenAiCredentials,
    SetAutoStartApiServer(bool),
}

pub struct SettingsUiState {
    pub active_tab: SettingsCategory,
    pub filter_query: String,
    pub update_status: UpdateCheckState,
    pub default_system_prompt: text_editor::Content,
    pub default_ctx_input: String,
    pub cpu_threads_input: String,
    pub ollama_url_input: String,
    pub openai_url_input: String,
    pub openai_key_input: String,
    pub ollama_ping_status: Option<(bool, String)>,
    pub ollama_ping_in_flight: bool,
    pub stderr_tail: Option<String>,
    pub stderr_expanded: bool,
    pub app_data_dir: String,
    pub runtime_logs_dir: String,
}

impl Default for SettingsUiState {
    fn default() -> Self {
        let settings = StudioSettings::default();
        let data_dir = resolve_yali_data_dir()
            .map_or_else(|| "./data".to_owned(), |p| p.to_string_lossy().into_owned());
        let runtime_dir = resolve_yali_data_dir().map_or_else(
            || "./runtime".to_owned(),
            |p| p.join("runtime").to_string_lossy().into_owned(),
        );
        Self {
            active_tab: SettingsCategory::General,
            filter_query: String::new(),
            update_status: UpdateCheckState::Idle,
            default_system_prompt: text_editor::Content::with_text(&settings.default_system_prompt),
            default_ctx_input: settings.default_context_length.to_string(),
            cpu_threads_input: String::new(),
            ollama_url_input: settings.ollama_url,
            openai_url_input: settings.openai_url,
            openai_key_input: String::new(),
            ollama_ping_status: None,
            ollama_ping_in_flight: false,
            stderr_tail: None,
            stderr_expanded: false,
            app_data_dir: data_dir,
            runtime_logs_dir: runtime_dir,
        }
    }
}

impl SettingsUiState {
    pub fn sync_from_settings(&mut self, settings: &StudioSettings) {
        self.default_system_prompt =
            text_editor::Content::with_text(&settings.default_system_prompt);
        self.default_ctx_input = settings.default_context_length.to_string();
        self.cpu_threads_input = settings
            .cpu_threads
            .map_or_else(String::new, |n| n.to_string());
        self.ollama_url_input.clone_from(&settings.ollama_url);
        self.openai_url_input.clone_from(&settings.openai_url);
        self.openai_key_input = settings.openai_api_key.clone().unwrap_or_default();
    }
}

pub fn settings_card_matches(query: &str, keywords: &[&str]) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return true;
    }
    let tokens: Vec<String> = trimmed
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    tokens.iter().all(|tok| {
        keywords
            .iter()
            .any(|kw| kw.to_ascii_lowercase().contains(tok.as_str()))
    })
}
