use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use yali_backend::resolve_llama_server_binary_async;
use yali_core::{BackendKind, GgufMetadata, ModelDescriptor, OffloadPlan};
use yali_hardware::{parse_gguf_file, plan_offload_with_mmproj};

use crate::coordinator::{CoordinatorWorker, OFFLOAD_KEY, SETTINGS_KEY};
use crate::coordinator_bootstrap::{build_provider, build_remote_endpoints, collect_mmproj_sizes};
use crate::coordinator_mmproj::{DetectedMmproj, detect_companion_mmproj};
use crate::message::{CoordinatorEvent, UiMessage};

impl CoordinatorWorker {
    pub(crate) async fn register_gguf(
        &mut self,
        path: String,
        mmproj_path: Option<String>,
        display_name: Option<String>,
        supports_reasoning: bool,
        context_length: u32,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let detected_mmproj =
            detect_companion_mmproj(Path::new(&path), mmproj_path.as_deref()).await?;
        let path_for_parse = path.clone();
        let gguf = tokio::task::spawn_blocking(move || parse_gguf_file(Path::new(&path_for_parse)))
            .await
            .map_err(|e| format!("gguf parser task failed: {e}"))?
            .map_err(|e| e.to_string())?;

        let mmproj_size_bytes = detected_mmproj.as_ref().map_or(0, |m| m.file_size_bytes);
        let (model, plan) = build_registered_gguf_model(
            path,
            detected_mmproj,
            display_name,
            supports_reasoning,
            context_length,
            gguf,
            self.hardware.as_ref(),
        );
        let notice = format!("Registered local GGUF model '{}'", model.display_name);
        self.repo
            .upsert_model(&model)
            .await
            .map_err(|e| e.to_string())?;
        self.offload_plans.insert(model.id.clone(), plan);
        self.sync_shared_offloads();
        let _ = self
            .repo
            .save_setting(OFFLOAD_KEY, &self.offload_plans)
            .await;
        let _ = output
            .send(UiMessage::Coordinator(CoordinatorEvent::ModelRegistered {
                model,
                offload_plan: Some(plan),
                mmproj_size_bytes,
                notice,
            }))
            .await;
        Ok(())
    }

    pub(crate) async fn save_remote_endpoint(
        &mut self,
        backend: BackendKind,
        base_url: String,
        api_key: Option<String>,
        explicit_model_id: Option<String>,
        supports_vision: bool,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        match backend {
            BackendKind::Ollama => self.settings.ollama_url.clone_from(&base_url),
            BackendKind::OpenAiCompatible => {
                self.settings.openai_url.clone_from(&base_url);
                self.settings.openai_api_key = api_key;
            }
            BackendKind::LlamaServerLocal => return Ok(()),
        }
        self.repo
            .save_setting(SETTINGS_KEY, &self.settings)
            .await
            .map_err(|e| e.to_string())?;
        self.refresh_remote_endpoints()?;

        if let Some(model_id) = explicit_model_id.as_ref() {
            let descriptor = ModelDescriptor {
                id: model_id.clone(),
                display_name: model_id.clone(),
                backend,
                location: base_url,
                gguf: None,
                mmproj_path: None,
                supports_reasoning: infer_reasoning_flag(model_id),
                supports_vision: supports_vision || infer_vision_flag(model_id),
            };
            self.repo
                .upsert_model(&descriptor)
                .await
                .map_err(|e| e.to_string())?;
        }
        let synced = self
            .sync_discovered_models(backend, explicit_model_id.is_some())
            .await?;
        let notice = match synced {
            Some(n) => format!("Saved {backend} endpoint ({n} models synced)"),
            None => format!("Saved {backend} endpoint and registered model"),
        };
        let llama_binary_available = self.check_llama_binary_available().await;
        let _ = output
            .send(UiMessage::Coordinator(CoordinatorEvent::SettingsSaved {
                settings: self.settings.clone(),
                llama_binary_available,
                notice: notice.clone(),
            }))
            .await;
        self.emit_models_updated(Some(notice), output).await
    }

    async fn sync_discovered_models(
        &self,
        backend: BackendKind,
        allow_offline: bool,
    ) -> Result<Option<usize>, String> {
        let list_res = match &self.unified_provider {
            Some(unified) => unified.list_models_for(backend).await,
            None => self.provider.list_models().await,
        };
        match list_res {
            Ok(discovered) => {
                let count = discovered.len();
                for model in discovered {
                    let _ = self.repo.upsert_model(&model).await;
                }
                Ok(Some(count))
            }
            Err(err) if allow_offline => {
                tracing::debug!("remote discovery skipped after explicit model add: {err}");
                Ok(None)
            }
            Err(err) => Err(err.to_string()),
        }
    }

    pub(crate) async fn refresh_models(
        &mut self,
        backend: BackendKind,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let count = self
            .sync_discovered_models(backend, false)
            .await?
            .unwrap_or(0);
        self.emit_models_updated(
            Some(format!("Synced {count} models from {backend}")),
            output,
        )
        .await
    }

    pub(crate) async fn emit_models_updated(
        &self,
        notice: Option<String>,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let models = self.repo.list_models().await.map_err(|e| e.to_string())?;
        let mmproj_sizes = collect_mmproj_sizes(&models).await;
        let offload_plans = self
            .offload_plans
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        let _ = output
            .send(UiMessage::Coordinator(CoordinatorEvent::ModelsUpdated {
                models,
                offload_plans,
                mmproj_sizes,
                notice,
            }))
            .await;
        Ok(())
    }

    pub(crate) async fn update_llama_binary(
        &mut self,
        binary_path: String,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let trimmed = binary_path.trim().to_owned();
        let resolved_str = if trimmed.is_empty() {
            resolve_llama_server_binary_async(PathBuf::from("llama-server"))
                .await
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            resolve_llama_server_binary_async(PathBuf::from(&trimmed))
                .await
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or(trimmed)
        };
        self.settings.llama_binary_path.clone_from(&resolved_str);
        let stored_opt = (!resolved_str.is_empty()).then_some(resolved_str.as_str());
        let _ = self.repo.save_llama_binary_path(stored_opt).await;
        self.repo
            .save_setting(SETTINGS_KEY, &self.settings)
            .await
            .map_err(|e| e.to_string())?;
        self.update_llama_binary_provider().await?;
        let llama_binary_available = self.check_llama_binary_available().await;
        let notice = if llama_binary_available {
            "Saved llama-server path (binary verified)".to_owned()
        } else if resolved_str.is_empty() {
            "Cleared llama-server path (none found on PATH)".to_owned()
        } else {
            format!("Saved path, but llama-server executable was not found at '{resolved_str}'.")
        };
        let _ = output
            .send(UiMessage::Coordinator(CoordinatorEvent::SettingsSaved {
                settings: self.settings.clone(),
                llama_binary_available,
                notice,
            }))
            .await;
        Ok(())
    }

    pub(crate) async fn check_llama_binary_available(&self) -> bool {
        match &self.unified_provider {
            Some(unified) => unified
                .health_check_for(BackendKind::LlamaServerLocal)
                .await
                .is_ok(),
            None => self.provider.health_check().await.is_ok(),
        }
    }

    pub(crate) fn refresh_remote_endpoints(&mut self) -> Result<(), String> {
        let (ollama, openai) = build_remote_endpoints(&self.settings);
        let next = match &self.unified_provider {
            Some(unified) => unified.with_remote_endpoints(ollama, openai),
            None => build_provider(&self.settings).map_err(|e| e.to_string())?,
        };
        self.provider = Arc::new(next.clone());
        self.unified_provider = Some(next);
        Ok(())
    }

    pub(crate) async fn update_llama_binary_provider(&mut self) -> Result<(), String> {
        if let Some(unified) = &self.unified_provider {
            unified
                .llama_manager()
                .set_binary_path(PathBuf::from(&self.settings.llama_binary_path))
                .await
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
        let next = build_provider(&self.settings).map_err(|e| e.to_string())?;
        if let Some(srv) = &self.server_rt.api_server {
            srv.set_llama_manager(Arc::clone(next.llama_manager()));
        }
        self.provider = Arc::new(next.clone());
        self.unified_provider = Some(next);
        Ok(())
    }
}

fn build_registered_gguf_model(
    path: String,
    detected_mmproj: Option<DetectedMmproj>,
    display_name: Option<String>,
    supports_reasoning: bool,
    context_length: u32,
    gguf: GgufMetadata,
    hardware: Option<&yali_core::HardwareProfile>,
) -> (ModelDescriptor, OffloadPlan) {
    let stem = Path::new(&path)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("local-gguf")
        .to_owned();
    let name = display_name.unwrap_or_else(|| stem.clone());
    let supports_vision = detected_mmproj
        .as_ref()
        .is_some_and(|m| m.has_vision_encoder);
    let mmproj_bytes = detected_mmproj
        .as_ref()
        .filter(|m| m.has_vision_encoder)
        .map_or(0, |m| m.file_size_bytes);
    let mmproj_path = detected_mmproj.map(|m| m.path);
    let plan = hardware
        .and_then(|hw| {
            plan_offload_with_mmproj(hw, &gguf, context_length.max(1), mmproj_bytes).ok()
        })
        .unwrap_or(OffloadPlan {
            n_gpu_layers: 0,
            total_layers: gguf.block_count.saturating_add(1),
            estimated_vram_bytes: 0,
            fits_entirely_in_vram: false,
        });
    let model = ModelDescriptor {
        id: stem.clone(),
        display_name: name,
        backend: BackendKind::LlamaServerLocal,
        location: path,
        gguf: Some(gguf),
        supports_vision,
        mmproj_path,
        supports_reasoning: supports_reasoning || infer_reasoning_flag(&stem),
    };
    (model, plan)
}

fn is_non_chat_name(lower: &str) -> bool {
    lower.contains("-asr")
        || lower.contains("_asr")
        || lower.contains("whisper")
        || lower.contains("embed")
        || lower.contains("rerank")
        || lower.contains("bge-")
}

fn infer_reasoning_flag(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if is_non_chat_name(&lower) {
        return false;
    }
    lower.contains("deepseek-r1")
        || lower.contains("qwq")
        || lower.contains("qwen3")
        || lower.contains("glm-z1")
        || lower.contains("thinking")
        || lower.contains("reason")
}

fn infer_vision_flag(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if is_non_chat_name(&lower) {
        return false;
    }
    lower.contains("gpt-4o")
        || lower.contains("gpt-4.1")
        || lower.contains("claude-3")
        || lower.contains("gemini")
        || lower.contains("llava")
        || lower.contains("-vl")
        || lower.contains("vision")
        || lower.contains("pixtral")
        || is_gemma3_vision_variant(&lower)
}

fn is_gemma3_vision_variant(lower: &str) -> bool {
    if !(lower.contains("gemma-3") || lower.contains("gemma3")) {
        return false;
    }
    if lower.contains("1b") || lower.contains("270m") {
        return false;
    }
    lower.contains("4b")
        || lower.contains("12b")
        || lower.contains("27b")
        || lower == "gemma3"
        || lower == "gemma3:latest"
}
