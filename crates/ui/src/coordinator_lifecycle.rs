use std::path::Path;

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use yali_core::{BackendKind, GenerationParams};
use yali_hardware::{inspect_mmproj_file, plan_offload_with_mmproj};
use yali_hub::HubBrowseOptions;

use crate::coordinator::{CoordinatorWorker, OFFLOAD_KEY, SETTINGS_KEY};
use crate::coordinator_mmproj::mmproj_file_size_if_present;
use crate::coordinator_preload::LocalModelLoadRequest;
use crate::message::{CoordinatorCommand, CoordinatorEvent, UiMessage};

impl CoordinatorWorker {
    pub(crate) async fn execute_lifecycle_command(
        &mut self,
        cmd: CoordinatorCommand,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        match cmd {
            CoordinatorCommand::SaveActiveModel { model_id } => {
                self.save_active_model_selection(model_id).await
            }
            CoordinatorCommand::SaveLifecycleSettings {
                auto_load_last_model,
                eject_model_on_exit,
            } => {
                self.save_lifecycle_settings(auto_load_last_model, eject_model_on_exit, output)
                    .await
            }
            CoordinatorCommand::UpdateModelCapabilities {
                model_id,
                supports_reasoning,
                supports_vision,
                mmproj_path,
            } => {
                self.update_model_capabilities(
                    model_id,
                    supports_reasoning,
                    supports_vision,
                    mmproj_path,
                    output,
                )
                .await
            }
            CoordinatorCommand::ShutdownForExit => self.shutdown_for_exit(output).await,
            CoordinatorCommand::ResyncLibraryModels => self.resync_library_models(output).await,
            CoordinatorCommand::SearchHubWithOptions {
                query,
                refresh_seed,
                bypass_cache,
            } => {
                self.dispatch_hub_search_with_options(
                    query,
                    HubBrowseOptions {
                        refresh_seed,
                        bypass_cache,
                    },
                );
                Ok(())
            }
            other => self.execute_aux_command(other, output).await,
        }
    }

    async fn execute_aux_command(
        &mut self,
        cmd: CoordinatorCommand,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        match cmd {
            CoordinatorCommand::ScanModelsFolder {
                root_dir,
                context_length,
            } => {
                self.scan_models_folder(root_dir, context_length, output)
                    .await
            }
            CoordinatorCommand::HandleDroppedGguf {
                path,
                active_model_id,
                context_length,
            } => {
                self.handle_dropped_gguf(path, active_model_id, context_length, output)
                    .await
            }
            CoordinatorCommand::PasteClipboardImage => self.paste_clipboard_image(output).await,
            CoordinatorCommand::GenerateServerApiKey => {
                self.generate_new_server_api_key(output).await
            }
            CoordinatorCommand::SendServerTestRequest { model_id } => {
                self.dispatch_server_test_request(model_id)
            }
            CoordinatorCommand::SyncVramSaver {
                flash_attention,
                kv_cache_quant,
                ctx_size,
            } => {
                let vision = self.server_rt.default_vision_enabled;
                self.sync_engine_spec(ctx_size, flash_attention, kv_cache_quant, vision);
                Ok(())
            }
            other => self.execute_model_load_or_settings(other, output).await,
        }
    }

    async fn execute_model_load_or_settings(
        &mut self,
        cmd: CoordinatorCommand,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        match cmd {
            CoordinatorCommand::LoadLocalModel {
                model_id,
                ctx_size,
                offload_plan,
                flash_attention,
                kv_cache_quant,
                vision_enabled,
                load_seq,
            } => {
                self.load_local_model(LocalModelLoadRequest {
                    model_id,
                    ctx_size,
                    offload_plan,
                    flash_attention,
                    kv_cache_quant,
                    vision_enabled,
                    load_seq,
                })
                .await
            }
            other => self.execute_settings_command(other, output).await,
        }
    }
    pub(crate) async fn save_active_model_selection(
        &mut self,
        model_id: Option<String>,
    ) -> Result<(), String> {
        if let Some(ref id) = model_id {
            self.settings.last_used_model_id = Some(id.clone());
            self.repo
                .save_last_used_model_id(Some(id))
                .await
                .map_err(|e| e.to_string())?;
        }
        self.settings.active_model_id = model_id;
        self.repo
            .save_setting(SETTINGS_KEY, &self.settings)
            .await
            .map_err(|e| e.to_string())
    }

    pub(crate) async fn save_lifecycle_settings(
        &mut self,
        auto_load_last_model: bool,
        eject_model_on_exit: bool,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let prev_eject = self.settings.eject_model_on_exit;
        self.settings.auto_load_last_model = auto_load_last_model;
        self.settings.eject_model_on_exit = eject_model_on_exit;
        self.repo
            .save_auto_load_last_model(auto_load_last_model)
            .await
            .map_err(|e| e.to_string())?;
        self.repo
            .save_eject_model_on_exit(eject_model_on_exit)
            .await
            .map_err(|e| e.to_string())?;
        self.repo
            .save_setting(SETTINGS_KEY, &self.settings)
            .await
            .map_err(|e| e.to_string())?;
        let engine_running = match &self.unified_provider {
            Some(unified) => {
                unified
                    .llama_manager()
                    .sync_eject_on_exit(eject_model_on_exit)
                    .await
            }
            None => false,
        };
        let notice = if eject_model_on_exit != prev_eject && engine_running {
            "Saved — reload active model to update exit policy for the running process".to_owned()
        } else {
            "Saved runtime lifecycle settings".to_owned()
        };
        let llama_binary_available = self.check_llama_binary_available().await;
        let _ = output
            .send(UiMessage::Coordinator(CoordinatorEvent::SettingsSaved {
                settings: self.settings.clone(),
                llama_binary_available,
                notice,
            }))
            .await;
        Ok(())
    }

    pub(crate) async fn update_model_capabilities(
        &mut self,
        model_id: String,
        supports_reasoning: bool,
        supports_vision: bool,
        mmproj_path: Option<String>,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let mut model = self
            .repo
            .get_model(&model_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("Model '{model_id}' not found"))?;
        let cleaned_mmproj = validate_mmproj_extension(mmproj_path.as_deref())?;
        if model.backend == BackendKind::LlamaServerLocal && supports_vision {
            self.verify_local_vision_mmproj(
                &mut model,
                supports_reasoning,
                cleaned_mmproj.clone(),
                output,
            )
            .await?;
        }
        model.supports_reasoning = supports_reasoning;
        model.supports_vision = supports_vision;
        model.mmproj_path = cleaned_mmproj;
        self.repo
            .upsert_model(&model)
            .await
            .map_err(|e| e.to_string())?;
        self.recompute_model_offload(&model).await;
        self.emit_models_updated(
            Some(format!("Updated capabilities for '{}'", model.display_name)),
            output,
        )
        .await
    }

    async fn verify_local_vision_mmproj(
        &mut self,
        model: &mut yali_core::ModelDescriptor,
        supports_reasoning: bool,
        cleaned_mmproj: Option<String>,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let Some(ref mmproj_str) = cleaned_mmproj else {
            return Err(
                "Attach a companion vision mmproj.gguf before enabling Vision for a local GGUF model."
                    .to_owned(),
            );
        };
        if !tokio::fs::try_exists(mmproj_str).await.unwrap_or(false) {
            return Ok(());
        }
        let mmproj_owned = mmproj_str.clone();
        let inspected =
            tokio::task::spawn_blocking(move || inspect_mmproj_file(Path::new(&mmproj_owned)))
                .await
                .map_err(|e| format!("mmproj inspection task failed: {e}"))?
                .map_err(|e| e.to_string())?;
        if inspected.has_vision_encoder {
            return Ok(());
        }
        model.supports_reasoning = supports_reasoning;
        model.supports_vision = false;
        model.mmproj_path = cleaned_mmproj;
        self.repo
            .upsert_model(model)
            .await
            .map_err(|e| e.to_string())?;
        self.emit_models_updated(None, output).await?;
        Err("Companion mmproj is audio-only and does not contain a vision encoder.".to_owned())
    }

    async fn recompute_model_offload(&mut self, model: &yali_core::ModelDescriptor) {
        let (Some(gguf), Some(hw)) = (model.gguf.as_ref(), self.hardware.as_ref()) else {
            return;
        };
        let mmproj_bytes = if model.is_vision_capable() {
            mmproj_file_size_if_present(model.mmproj_path.as_deref()).await
        } else {
            0
        };
        let ctx = GenerationParams::default()
            .context_length
            .min(gguf.context_length.max(1));
        if let Ok(plan) = plan_offload_with_mmproj(hw, gguf, ctx, mmproj_bytes) {
            self.offload_plans.insert(model.id.clone(), plan);
            self.sync_shared_offloads();
            let _ = self
                .repo
                .save_setting(OFFLOAD_KEY, &self.offload_plans)
                .await;
        }
    }

    pub(crate) async fn shutdown_for_exit(
        &mut self,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        if let Some(token) = self.startup_warm_cancel.take() {
            token.cancel();
        }
        for (_, token) in self.active_cancels.drain() {
            token.cancel();
        }
        if let Some(srv) = self.server_rt.api_server.take() {
            srv.stop().await;
        }
        if let Some(unified) = &self.unified_provider {
            unified.llama_manager().cancel_active_boot();
            unified
                .llama_manager()
                .set_eject_on_exit(self.settings.eject_model_on_exit);
            if self.settings.eject_model_on_exit {
                let _ = unified.shutdown().await;
            }
        }
        if let Some(notify) = &self.shutdown_done {
            notify.notify_one();
        }
        let _ = output
            .send(UiMessage::Coordinator(CoordinatorEvent::ExitReady))
            .await;
        Ok(())
    }
}

fn validate_mmproj_extension(mmproj_path: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = mmproj_path.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let is_gguf = Path::new(raw)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("gguf"));
    if !is_gguf {
        return Err(format!("Companion mmproj must be a .gguf file: {raw}"));
    }
    Ok(Some(raw.to_owned()))
}
