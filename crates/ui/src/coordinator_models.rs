use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use yali_backend::{BackendConfig, EndpointConfig, LlamaServerConfig, UnifiedInferenceProvider};
use yali_core::{BackendKind, CoreError, HardwareProfile, ModelDescriptor, OffloadPlan};
use yali_hardware::{parse_gguf_file, plan_offload};
use yali_storage::SqliteRepository;

use crate::coordinator::{CoordinatorWorker, OFFLOAD_KEY, SETTINGS_KEY};
use crate::coordinator_studio::detect_companion_mmproj;
use crate::message::{CoordinatorEvent, StudioSettings, UiMessage};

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

        let stem = Path::new(&path)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("local-gguf")
            .to_owned();
        let name = display_name.unwrap_or_else(|| stem.clone());
        let plan = self
            .hardware
            .as_ref()
            .and_then(|hw| plan_offload(hw, &gguf, context_length.max(1)).ok())
            .unwrap_or(OffloadPlan {
                n_gpu_layers: 0,
                total_layers: gguf.block_count,
                estimated_vram_bytes: 0,
                fits_entirely_in_vram: false,
            });
        let model = ModelDescriptor {
            id: stem.clone(),
            display_name: name.clone(),
            backend: BackendKind::LlamaServerLocal,
            location: path,
            gguf: Some(gguf),
            supports_vision: detected_mmproj.is_some(),
            mmproj_path: detected_mmproj,
            supports_reasoning: supports_reasoning || infer_reasoning_flag(&stem),
        };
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
                notice: format!("Registered local GGUF model '{name}'"),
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
        self.rebuild_unified_provider().await?;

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

    async fn emit_models_updated(
        &self,
        notice: Option<String>,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let models = self.repo.list_models().await.map_err(|e| e.to_string())?;
        let offload_plans = self
            .offload_plans
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        let _ = output
            .send(UiMessage::Coordinator(CoordinatorEvent::ModelsUpdated {
                models,
                offload_plans,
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
        self.settings.llama_binary_path.clone_from(&binary_path);
        let _ = self.repo.save_llama_binary_path(Some(&binary_path)).await;
        self.repo
            .save_setting(SETTINGS_KEY, &self.settings)
            .await
            .map_err(|e| e.to_string())?;
        self.rebuild_unified_provider().await?;
        let health_res = match &self.unified_provider {
            Some(unified) => {
                unified
                    .health_check_for(BackendKind::LlamaServerLocal)
                    .await
            }
            None => self.provider.health_check().await,
        };
        let llama_binary_available = health_res.is_ok();
        let notice = match health_res {
            Ok(()) => "Saved llama-server path (binary verified)".to_owned(),
            Err(err) => format!("Saved llama-server path ({err})"),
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

    pub(crate) async fn rebuild_unified_provider(&mut self) -> Result<(), String> {
        if let Some(unified) = &self.unified_provider {
            let _ = unified.shutdown().await;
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

fn infer_reasoning_flag(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("deepseek-r1")
        || lower.contains("qwq")
        || lower.contains("thinking")
        || lower.contains("reason")
}

fn infer_vision_flag(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("gpt-4o")
        || lower.contains("gpt-4.1")
        || lower.contains("claude-3")
        || lower.contains("gemini")
        || lower.contains("llava")
        || lower.contains("-vl")
        || lower.contains("vision")
        || lower.contains("pixtral")
        || lower.contains("gemma-3")
}

pub(crate) async fn load_bootstrap_repo_data(
    repo: &SqliteRepository,
) -> (
    StudioSettings,
    HashMap<String, OffloadPlan>,
    Vec<yali_core::Conversation>,
    Vec<ModelDescriptor>,
    Option<String>,
) {
    let mut settings = repo
        .load_setting::<StudioSettings>(SETTINGS_KEY)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    if let Ok(Some(saved_bin)) = repo.load_llama_binary_path().await {
        settings.llama_binary_path = saved_bin;
    }
    let offload_plans = repo
        .load_setting::<HashMap<String, OffloadPlan>>(OFFLOAD_KEY)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    let conversations = repo.list_conversations().await.unwrap_or_default();
    let models = repo.list_models().await.unwrap_or_default();
    let hf_token = repo.load_hf_token().await.ok().flatten();
    (settings, offload_plans, conversations, models, hf_token)
}

pub(crate) fn seed_missing_offloads(
    models: &[ModelDescriptor],
    hardware: Option<&HardwareProfile>,
    offload_plans: &mut HashMap<String, OffloadPlan>,
) {
    for model in models {
        if let Some(gguf) = &model.gguf
            && !offload_plans.contains_key(&model.id)
        {
            let computed = hardware
                .and_then(|hw| plan_offload(hw, gguf, gguf.context_length).ok())
                .unwrap_or(OffloadPlan {
                    n_gpu_layers: 0,
                    total_layers: gguf.block_count,
                    estimated_vram_bytes: 0,
                    fits_entirely_in_vram: false,
                });
            offload_plans.insert(model.id.clone(), computed);
        }
    }
}

pub(crate) async fn open_repository() -> Result<SqliteRepository, String> {
    if let Some(db_path) = resolve_database_path()
        && let Ok(repo) = SqliteRepository::connect(db_path).await
    {
        return Ok(repo);
    }
    SqliteRepository::open_in_memory().map_err(|e| e.to_string())
}

fn resolve_database_path() -> Option<PathBuf> {
    if let Ok(override_path) = std::env::var("YALI_DB_PATH")
        && !override_path.trim().is_empty()
    {
        return Some(PathBuf::from(override_path));
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        return Some(Path::new(&xdg).join("yali").join("yali.db"));
    }
    if cfg!(target_os = "windows")
        && let Ok(appdata) = std::env::var("LOCALAPPDATA")
        && !appdata.trim().is_empty()
    {
        return Some(Path::new(&appdata).join("yali").join("yali.db"));
    }
    let home = std::env::var("HOME").ok()?;
    if cfg!(target_os = "macos") {
        Some(Path::new(&home).join("Library/Application Support/yali/yali.db"))
    } else {
        Some(Path::new(&home).join(".local/share/yali/yali.db"))
    }
}

pub(crate) fn build_provider(
    settings: &StudioSettings,
) -> Result<UnifiedInferenceProvider, CoreError> {
    let mut openai = EndpointConfig::new(&settings.openai_url);
    if let Some(key) = &settings.openai_api_key {
        openai = openai.with_api_key(key);
    }
    UnifiedInferenceProvider::new(BackendConfig {
        default_kind: BackendKind::LlamaServerLocal,
        llama_server: LlamaServerConfig {
            binary_path: PathBuf::from(&settings.llama_binary_path),
            ..LlamaServerConfig::default()
        },
        local_models_dir: None,
        ollama: EndpointConfig::new(&settings.ollama_url),
        openai_compatible: openai,
    })
}
