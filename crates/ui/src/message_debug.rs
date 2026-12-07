use std::fmt;

use crate::message::{BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent, UiMessage};

impl fmt::Debug for BootstrapSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BootstrapSnapshot")
            .field("conversations", &self.conversations.len())
            .field("models", &self.models.len())
            .field("offload_plans", &self.offload_plans.len())
            .field("mmproj_sizes", &self.mmproj_sizes.len())
            .field("hardware", &self.hardware)
            .field("settings", &self.settings)
            .field("downloads", &self.downloads.len())
            .field("hf_token", &self.hf_token.as_ref().map(|_| "<redacted>"))
            .field("llama_binary_available", &self.llama_binary_available)
            .field("prompt_presets", &self.prompt_presets.len())
            .field("sampling_profiles", &self.sampling_profiles.len())
            .field("storage_warning", &self.storage_warning)
            .finish()
    }
}

impl fmt::Debug for CoordinatorCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SaveRemoteEndpoint {
                backend,
                base_url,
                api_key,
                explicit_model_id,
                supports_vision,
            } => f
                .debug_struct("SaveRemoteEndpoint")
                .field("backend", backend)
                .field("base_url", base_url)
                .field("api_key", &api_key.as_ref().map(|_| "<redacted>"))
                .field("explicit_model_id", explicit_model_id)
                .field("supports_vision", supports_vision)
                .finish(),
            Self::SaveHubSettings {
                hf_token,
                default_models_dir,
            } => f
                .debug_struct("SaveHubSettings")
                .field("hf_token", &hf_token.as_ref().map(|_| "<redacted>"))
                .field("default_models_dir", default_models_dir)
                .finish(),
            Self::Core(cmd) => f.debug_tuple("Core").field(cmd).finish(),
            other => fmt_non_secret_command(other, f),
        }
    }
}

fn fmt_non_secret_command(cmd: &CoordinatorCommand, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match cmd {
        CoordinatorCommand::SaveConversation(c) => {
            f.debug_tuple("SaveConversation").field(&c.id).finish()
        }
        CoordinatorCommand::SyncConversation(c) => {
            f.debug_tuple("SyncConversation").field(&c.id).finish()
        }
        CoordinatorCommand::SetActiveLeaf {
            conversation_id,
            active_leaf_id,
        } => f
            .debug_struct("SetActiveLeaf")
            .field("conversation_id", conversation_id)
            .field("active_leaf_id", active_leaf_id)
            .finish(),
        CoordinatorCommand::PersistMessage(m) => {
            f.debug_tuple("PersistMessage").field(&m.id).finish()
        }
        CoordinatorCommand::SearchConversations { query } => f
            .debug_struct("SearchConversations")
            .field("query", query)
            .finish(),
        CoordinatorCommand::RegisterGguf { path, .. } => {
            f.debug_struct("RegisterGguf").field("path", path).finish()
        }
        CoordinatorCommand::DeleteModel { model_id } => f
            .debug_struct("DeleteModel")
            .field("model_id", model_id)
            .finish(),
        CoordinatorCommand::SaveOffloadPlan { model_id, plan } => f
            .debug_struct("SaveOffloadPlan")
            .field("model_id", model_id)
            .field("plan", plan)
            .finish(),
        CoordinatorCommand::SaveLlamaBinaryPath { binary_path } => f
            .debug_struct("SaveLlamaBinaryPath")
            .field("binary_path", binary_path)
            .finish(),
        CoordinatorCommand::SaveActiveModel { model_id } => f
            .debug_struct("SaveActiveModel")
            .field("model_id", model_id)
            .finish(),
        CoordinatorCommand::SaveLifecycleSettings {
            auto_load_last_model,
            eject_model_on_exit,
        } => f
            .debug_struct("SaveLifecycleSettings")
            .field("auto_load_last_model", auto_load_last_model)
            .field("eject_model_on_exit", eject_model_on_exit)
            .finish(),
        other => fmt_studio_command(other, f),
    }
}

fn fmt_studio_command(cmd: &CoordinatorCommand, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match cmd {
        CoordinatorCommand::UpdateModelCapabilities { model_id, .. } => f
            .debug_struct("UpdateModelCapabilities")
            .field("model_id", model_id)
            .finish(),
        CoordinatorCommand::ShutdownForExit => f.write_str("ShutdownForExit"),
        CoordinatorCommand::StartChatStream { request, .. } => f
            .debug_struct("StartChatStream")
            .field("request_id", &request.request_id)
            .finish(),
        CoordinatorCommand::StartChatStreamWithDocs {
            request, documents, ..
        } => f
            .debug_struct("StartChatStreamWithDocs")
            .field("request_id", &request.request_id)
            .field("documents", &documents.len())
            .finish(),
        CoordinatorCommand::StartHubDownload { download_id, .. } => f
            .debug_struct("StartHubDownload")
            .field("download_id", download_id)
            .finish(),
        CoordinatorCommand::SearchHubWithOptions {
            refresh_seed,
            bypass_cache,
            ..
        } => f
            .debug_struct("SearchHubWithOptions")
            .field("refresh_seed", refresh_seed)
            .field("bypass_cache", bypass_cache)
            .finish(),
        CoordinatorCommand::UpsertPromptPreset(p) => {
            f.debug_tuple("UpsertPromptPreset").field(&p.id).finish()
        }
        CoordinatorCommand::DeletePromptPreset(id) => {
            f.debug_tuple("DeletePromptPreset").field(id).finish()
        }
        CoordinatorCommand::UpsertSamplingProfile(p) => {
            f.debug_tuple("UpsertSamplingProfile").field(&p.id).finish()
        }
        CoordinatorCommand::DeleteSamplingProfile(id) => {
            f.debug_tuple("DeleteSamplingProfile").field(id).finish()
        }
        other => fmt_aux_command(other, f),
    }
}

fn fmt_aux_command(cmd: &CoordinatorCommand, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match cmd {
        CoordinatorCommand::LoadAttachment { path } => f
            .debug_struct("LoadAttachment")
            .field("path", path)
            .finish(),
        CoordinatorCommand::ExportConversation { format, .. } => f
            .debug_struct("ExportConversation")
            .field("format", format)
            .finish(),
        CoordinatorCommand::OpenFilePicker { target, .. } => f
            .debug_struct("OpenFilePicker")
            .field("target", target)
            .finish(),
        CoordinatorCommand::ResyncLibraryModels => f.write_str("ResyncLibraryModels"),
        CoordinatorCommand::ScanModelsFolder { root_dir, .. } => f
            .debug_struct("ScanModelsFolder")
            .field("root_dir", root_dir)
            .finish(),
        CoordinatorCommand::HandleDroppedGguf { path, .. } => f
            .debug_struct("HandleDroppedGguf")
            .field("path", path)
            .finish(),
        CoordinatorCommand::PasteClipboardImage => f.write_str("PasteClipboardImage"),
        CoordinatorCommand::GenerateServerApiKey => f.write_str("GenerateServerApiKey"),
        CoordinatorCommand::SendServerTestRequest { model_id } => f
            .debug_struct("SendServerTestRequest")
            .field("model_id", model_id)
            .finish(),
        CoordinatorCommand::SyncVramSaver {
            flash_attention,
            kv_cache_quant,
            ctx_size,
        } => f
            .debug_struct("SyncVramSaver")
            .field("flash_attention", flash_attention)
            .field("kv_cache_quant", kv_cache_quant)
            .field("ctx_size", ctx_size)
            .finish(),
        CoordinatorCommand::LoadLocalModel {
            model_id,
            ctx_size,
            load_seq,
            ..
        } => f
            .debug_struct("LoadLocalModel")
            .field("model_id", model_id)
            .field("ctx_size", ctx_size)
            .field("load_seq", load_seq)
            .finish(),
        _ => Ok(()),
    }
}

impl fmt::Debug for CoordinatorEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ServerApiKeyGenerated(_) => f
                .debug_tuple("ServerApiKeyGenerated")
                .field(&"<redacted>")
                .finish(),
            Self::Bootstrapped(snap) => f.debug_tuple("Bootstrapped").field(snap).finish(),
            Self::ApiServerStatusChanged { status, notice } => f
                .debug_struct("ApiServerStatusChanged")
                .field("status", status)
                .field("notice", notice)
                .finish(),
            Self::ServerTestCompleted {
                status, latency_ms, ..
            } => f
                .debug_struct("ServerTestCompleted")
                .field("status", status)
                .field("latency_ms", latency_ms)
                .finish(),
            Self::Error(err) => f.debug_tuple("Error").field(err).finish(),
            _ => f.write_str("CoordinatorEvent(..)"),
        }
    }
}

impl fmt::Debug for UiMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RemoteApiKeyInputChanged(_) => f
                .debug_tuple("RemoteApiKeyInputChanged")
                .field(&"<redacted>")
                .finish(),
            Self::HfTokenInputChanged(_) => f
                .debug_tuple("HfTokenInputChanged")
                .field(&"<redacted>")
                .finish(),
            Self::ServerApiKeyInputChanged(_) => f
                .debug_tuple("ServerApiKeyInputChanged")
                .field(&"<redacted>")
                .finish(),
            Self::Coordinator(ev) => f.debug_tuple("Coordinator").field(ev).finish(),
            Self::Stream(ev) => f.debug_tuple("Stream").field(ev).finish(),
            Self::SwitchView(v) => f.debug_tuple("SwitchView").field(v).finish(),
            Self::MarkdownLinkClicked(url) => {
                f.debug_tuple("MarkdownLinkClicked").field(url).finish()
            }
            _ => f.write_str("UiMessage(..)"),
        }
    }
}
