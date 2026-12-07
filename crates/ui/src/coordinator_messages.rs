use tokio::sync::mpsc;
use yali_core::{
    ApiRequestLog, ApiServerStatus, AppCommand, BackendKind, ChatMessage, Conversation,
    ConversationId, DownloadId, DownloadJob, EngineInstallProgress, ExportFormat, HardwareProfile,
    HubModelDetails, HubModelSummary, HubSearchQuery, ImageAttachment, InferenceRequest,
    KvCacheQuant, MessageId, ModelDescriptor, OffloadPlan, PendingAttachment, QuantOption,
    SamplingProfile, SystemPromptPreset, TextAttachment, ThemeMode,
};

use crate::message_types::{FilePickerTarget, StudioSettings};
use crate::settings_state::UpdateCheckState;

#[derive(Clone)]
pub struct BootstrapSnapshot {
    pub conversations: Vec<Conversation>,
    pub models: Vec<ModelDescriptor>,
    pub offload_plans: Vec<(String, OffloadPlan)>,
    pub mmproj_sizes: Vec<(String, u64)>,
    pub hardware: Option<HardwareProfile>,
    pub settings: StudioSettings,
    pub downloads: Vec<DownloadJob>,
    pub hf_token: Option<String>,
    pub llama_binary_available: bool,
    pub prompt_presets: Vec<SystemPromptPreset>,
    pub sampling_profiles: Vec<SamplingProfile>,
    pub storage_warning: Option<String>,
}

#[derive(Clone)]
pub enum CoordinatorCommand {
    Core(AppCommand),
    SaveConversation(Conversation),
    SyncConversation(Conversation),
    SetActiveLeaf {
        conversation_id: ConversationId,
        active_leaf_id: Option<MessageId>,
    },
    PersistMessage(ChatMessage),
    SearchConversations {
        query: String,
    },
    RegisterGguf {
        path: String,
        mmproj_path: Option<String>,
        display_name: Option<String>,
        supports_reasoning: bool,
        context_length: u32,
    },
    SaveRemoteEndpoint {
        backend: BackendKind,
        base_url: String,
        api_key: Option<String>,
        explicit_model_id: Option<String>,
        supports_vision: bool,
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
    SaveLifecycleSettings {
        auto_load_last_model: bool,
        eject_model_on_exit: bool,
    },
    UpdateModelCapabilities {
        model_id: String,
        supports_reasoning: bool,
        supports_vision: bool,
        mmproj_path: Option<String>,
    },
    ShutdownForExit,
    StartChatStream {
        conversation: Box<Conversation>,
        request: Box<InferenceRequest>,
        sync_messages: bool,
    },
    StartChatStreamWithDocs {
        conversation: Box<Conversation>,
        request: Box<InferenceRequest>,
        user_message_id: MessageId,
        raw_prompt: String,
        documents: Vec<TextAttachment>,
        sync_messages: bool,
    },
    StartHubDownload {
        download_id: DownloadId,
        summary: Box<HubModelSummary>,
        option: Box<QuantOption>,
    },
    SearchHubWithOptions {
        query: HubSearchQuery,
        refresh_seed: u32,
        bypass_cache: bool,
    },
    SaveHubSettings {
        hf_token: Option<String>,
        default_models_dir: String,
    },
    UpsertPromptPreset(SystemPromptPreset),
    DeletePromptPreset(String),
    UpsertSamplingProfile(SamplingProfile),
    DeleteSamplingProfile(String),
    LoadAttachment {
        path: String,
    },
    ExportConversation {
        conversation: Box<Conversation>,
        format: ExportFormat,
    },
    OpenFilePicker {
        target: FilePickerTarget,
        initial_dir: Option<String>,
    },
    ResyncLibraryModels,
    ScanModelsFolder {
        root_dir: String,
        context_length: u32,
    },
    HandleDroppedGguf {
        path: String,
        active_model_id: Option<String>,
        context_length: u32,
    },
    PasteClipboardImage,
    GenerateServerApiKey,
    SendServerTestRequest {
        model_id: String,
    },
    SyncVramSaver {
        flash_attention: bool,
        kv_cache_quant: KvCacheQuant,
        ctx_size: u32,
    },
    LoadLocalModel {
        model_id: String,
        ctx_size: u32,
        offload_plan: Option<OffloadPlan>,
        flash_attention: bool,
        kv_cache_quant: KvCacheQuant,
        vision_enabled: bool,
        load_seq: u64,
    },
    SaveStudioSettings(Box<StudioSettings>),
    CheckForAppUpdates,
    TestOllamaEndpoint {
        base_url: String,
    },
    FetchEngineStderrTail,
    OpenLocalDirectory {
        path: String,
    },
}

#[derive(Clone)]
pub enum CoordinatorEvent {
    Ready(mpsc::UnboundedSender<CoordinatorCommand>),
    Bootstrapped(Box<BootstrapSnapshot>),
    HardwareUpdated(HardwareProfile),
    ModelsUpdated {
        models: Vec<ModelDescriptor>,
        offload_plans: Vec<(String, OffloadPlan)>,
        mmproj_sizes: Vec<(String, u64)>,
        notice: Option<String>,
    },
    ModelRegistered {
        model: ModelDescriptor,
        offload_plan: Option<OffloadPlan>,
        mmproj_size_bytes: u64,
        notice: String,
    },
    ModelLoadFinished {
        model_id: String,
        display_name: String,
        load_seq: u64,
        error: Option<String>,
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
    ServerApiKeyGenerated(String),
    ServerTestCompleted {
        status: u16,
        latency_ms: u64,
        preview: Option<String>,
        error: Option<String>,
    },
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
    PresetsUpdated {
        prompt_presets: Vec<SystemPromptPreset>,
        sampling_profiles: Vec<SamplingProfile>,
        notice: String,
    },
    AttachmentLoaded(PendingAttachment),
    MessageRetrievalApplied {
        conversation_id: ConversationId,
        message_id: MessageId,
        content: String,
        badges: Vec<String>,
    },
    ClipboardImageLoaded(ImageAttachment),
    ConversationExported {
        path: String,
        format: ExportFormat,
    },
    PathPicked {
        target: FilePickerTarget,
        path: String,
    },
    ThemeModeLoaded(ThemeMode),
    UpdateCheckFinished(UpdateCheckState),
    OllamaPingFinished {
        ok: bool,
        detail: String,
    },
    EngineStderrTailLoaded(Option<String>),
    ModelIdleUnloaded {
        notice: String,
    },
    ExitReady,
    Error(String),
}
