use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use tokio::sync::{broadcast, mpsc};
use yali_core::{
    DownloadId, HardwareProfile, HubModelSummary, HubSearchQuery, OffloadPlan, QuantOption,
};
use yali_hardware::plan_offload_with_mmproj;
use yali_hub::{DownloadEvent, DownloadManager, HubClient, HubClientConfig};
use yali_storage::SqliteRepository;

use crate::coordinator::{CoordinatorWorker, OFFLOAD_KEY, SETTINGS_KEY};
use crate::coordinator_mmproj::mmproj_file_size_if_present;
use crate::message::{CoordinatorEvent, UiMessage};

pub(crate) fn init_hub_services(
    repo: &SqliteRepository,
    hf_token: Option<String>,
) -> Result<(HubClient, DownloadManager), yali_core::CoreError> {
    let client = HubClient::new(HubClientConfig {
        hf_token,
        ..HubClientConfig::default()
    })?;
    let manager = DownloadManager::new(client.clone(), Arc::new(repo.clone()));
    Ok((client, manager))
}

pub(crate) fn spawn_download_event_bridge(
    mut rx: broadcast::Receiver<DownloadEvent>,
    tx: mpsc::Sender<CoordinatorEvent>,
    hardware: Option<HardwareProfile>,
) {
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(DownloadEvent::Updated(job)) => {
                    if tx
                        .send(CoordinatorEvent::DownloadUpdated(Box::new(job)))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Ok(DownloadEvent::ModelRegistered { model, .. }) => {
                    let mmproj_bytes = if model.is_vision_capable() {
                        mmproj_file_size_if_present(model.mmproj_path.as_deref()).await
                    } else {
                        0
                    };
                    let offload_plan = model.gguf.as_ref().map(|gguf| {
                        hardware
                            .as_ref()
                            .and_then(|hw| {
                                plan_offload_with_mmproj(
                                    hw,
                                    gguf,
                                    gguf.context_length.min(4096),
                                    mmproj_bytes,
                                )
                                .ok()
                            })
                            .unwrap_or(OffloadPlan {
                                n_gpu_layers: 0,
                                total_layers: gguf.block_count.saturating_add(1),
                                estimated_vram_bytes: 0,
                                fits_entirely_in_vram: false,
                            })
                    });
                    let notice = format!("Downloaded and registered '{}'", model.display_name);
                    if tx
                        .send(CoordinatorEvent::ModelRegistered {
                            model,
                            offload_plan,
                            notice,
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

impl CoordinatorWorker {
    pub(crate) fn dispatch_hub_search(&self, query: HubSearchQuery) {
        let client = self.hub_client.clone();
        let hardware = self.hardware.clone();
        let tx = self.hub_events_tx.clone();
        tokio::spawn(async move {
            let ev = match client.search_models(&query, hardware.as_ref()).await {
                Ok(results) => CoordinatorEvent::HubSearchResults { query, results },
                Err(err) => CoordinatorEvent::Error(format!("Hub search failed: {err}")),
            };
            let _ = tx.send(ev).await;
        });
    }

    pub(crate) fn dispatch_hub_inspect(&self, repo_id: String) {
        let client = self.hub_client.clone();
        let hardware = self.hardware.clone();
        let tx = self.hub_events_tx.clone();
        tokio::spawn(async move {
            let ev = match client
                .fetch_model_details(&repo_id, hardware.as_ref())
                .await
            {
                Ok(details) => CoordinatorEvent::HubModelDetailsLoaded(Box::new(details)),
                Err(err) => CoordinatorEvent::Error(format!("Failed to load {repo_id}: {err}")),
            };
            let _ = tx.send(ev).await;
        });
    }

    pub(crate) async fn start_hub_download(
        &self,
        download_id: DownloadId,
        summary: HubModelSummary,
        option: QuantOption,
    ) -> Result<(), String> {
        let dir_name = summary.repo_id.replace('/', "--");
        let target_dir = PathBuf::from(&self.settings.default_models_dir).join(dir_name);
        self.download_manager
            .start_quant_download(download_id, &summary, &option, target_dir)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub(crate) async fn pause_download(&self, id: DownloadId) -> Result<(), String> {
        self.download_manager
            .pause(&id)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub(crate) async fn resume_download(&self, id: DownloadId) -> Result<(), String> {
        self.download_manager
            .resume(&id)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub(crate) async fn cancel_download(&self, id: DownloadId) -> Result<(), String> {
        self.download_manager
            .cancel(&id)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub(crate) async fn save_hub_settings(
        &mut self,
        hf_token: Option<String>,
        default_models_dir: String,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let clean_token = hf_token
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty());
        let clean_dir = default_models_dir.trim().to_owned();
        if clean_dir.is_empty() || !Path::new(&clean_dir).is_absolute() {
            return Err("Default models directory must be a non-empty absolute path.".to_owned());
        }
        self.repo
            .save_hf_token(clean_token.as_deref())
            .await
            .map_err(|e| e.to_string())?;
        self.hub_client.set_hf_token(clean_token.clone());
        self.settings.default_models_dir.clone_from(&clean_dir);
        self.repo
            .save_setting(SETTINGS_KEY, &self.settings)
            .await
            .map_err(|e| e.to_string())?;

        let configured = clean_token.is_some();
        let notice = if configured {
            "Saved Hugging Face token and default models directory".to_owned()
        } else {
            "Saved default models directory (no HF token configured)".to_owned()
        };
        let _ = output
            .send(UiMessage::Coordinator(CoordinatorEvent::HubSettingsSaved {
                hf_token_configured: configured,
                default_models_dir: clean_dir,
                notice,
            }))
            .await;
        Ok(())
    }

    pub(crate) async fn forward_hub_event(
        &mut self,
        event: CoordinatorEvent,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) {
        self.maybe_sync_engine_event(&event).await;
        if let CoordinatorEvent::ModelRegistered {
            ref model,
            offload_plan: Some(plan),
            ..
        } = event
        {
            self.offload_plans.insert(model.id.clone(), plan);
            self.sync_shared_offloads();
            let _ = self
                .repo
                .save_setting(OFFLOAD_KEY, &self.offload_plans)
                .await;
        }
        let _ = output.send(UiMessage::Coordinator(event)).await;
    }
}
