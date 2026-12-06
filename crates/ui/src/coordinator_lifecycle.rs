use std::path::Path;

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;

use crate::coordinator::{CoordinatorWorker, SETTINGS_KEY};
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
            other => self.execute_studio_command(other, output).await,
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
        if let Some(unified) = &self.unified_provider {
            unified
                .llama_manager()
                .set_eject_on_exit(eject_model_on_exit);
        }
        let llama_binary_available = self.check_llama_binary_available().await;
        let _ = output
            .send(UiMessage::Coordinator(CoordinatorEvent::SettingsSaved {
                settings: self.settings.clone(),
                llama_binary_available,
                notice: "Saved runtime lifecycle settings".to_owned(),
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
        let cleaned_mmproj = match mmproj_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => {
                let p = Path::new(raw);
                let is_gguf = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("gguf"));
                if !is_gguf {
                    return Err(format!("Companion mmproj must be a .gguf file: {raw}"));
                }
                Some(raw.to_owned())
            }
            None => None,
        };
        model.supports_reasoning = supports_reasoning;
        model.supports_vision = supports_vision || cleaned_mmproj.is_some();
        model.mmproj_path = cleaned_mmproj;
        self.repo
            .upsert_model(&model)
            .await
            .map_err(|e| e.to_string())?;
        self.emit_models_updated(
            Some(format!("Updated capabilities for '{}'", model.display_name)),
            output,
        )
        .await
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
            notify.notify_waiters();
        }
        let _ = output
            .send(UiMessage::Coordinator(CoordinatorEvent::ExitReady))
            .await;
        Ok(())
    }
}
