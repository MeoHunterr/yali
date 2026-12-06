use std::collections::HashMap;
use std::path::{Path, PathBuf};

use futures::channel::mpsc as futures_mpsc;
use yali_core::{BackendKind, GenerationParams, HardwareProfile, ModelDescriptor, OffloadPlan};
use yali_hardware::{inspect_mmproj_file, parse_gguf_file, plan_offload_with_mmproj};
use yali_storage::SqliteRepository;

use crate::coordinator::{CoordinatorWorker, OFFLOAD_KEY};
use crate::coordinator_mmproj::{detect_companion_mmproj, mmproj_file_size_if_present};
use crate::coordinator_model_meta::is_non_chat_name;
use crate::message::UiMessage;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResyncSummary {
    pub inspected: usize,
    pub updated: usize,
}

pub async fn resync_registered_models(
    repo: &SqliteRepository,
    models: &mut [ModelDescriptor],
    offload_plans: &mut HashMap<String, OffloadPlan>,
    hardware: Option<&HardwareProfile>,
) -> ResyncSummary {
    let mut summary = ResyncSummary::default();
    let mut offload_changed = false;

    for model in models.iter_mut() {
        if model.backend != BackendKind::LlamaServerLocal {
            continue;
        }
        summary.inspected += 1;
        let original = model.clone();
        resync_single_local_model(model).await;
        if *model != original {
            summary.updated += 1;
            if let Err(err) = repo.upsert_model(model).await {
                tracing::warn!(model_id = %model.id, "failed to persist resynced model: {err}");
            }
            if recompute_offload_entry(model, offload_plans, hardware).await {
                offload_changed = true;
            }
        }
    }

    if offload_changed {
        let _ = repo.save_setting(OFFLOAD_KEY, offload_plans).await;
    }
    summary
}

async fn resync_single_local_model(model: &mut ModelDescriptor) {
    let non_chat = is_non_chat_name(&model.id.to_ascii_lowercase())
        || is_non_chat_name(&model.display_name.to_ascii_lowercase());
    if non_chat {
        model.supports_vision = false;
        model.supports_reasoning = false;
    }

    let model_path = PathBuf::from(&model.location);
    let model_exists = tokio::fs::metadata(&model_path)
        .await
        .is_ok_and(|m| m.is_file());
    if model_exists && model.gguf.is_none() {
        let owned = model_path.clone();
        if let Ok(Ok(parsed)) = tokio::task::spawn_blocking(move || parse_gguf_file(&owned)).await {
            model.gguf = Some(parsed);
        }
    }

    if non_chat {
        return;
    }
    reconcile_vision_mmproj(model, &model_path, model_exists).await;
}

async fn reconcile_vision_mmproj(
    model: &mut ModelDescriptor,
    model_path: &Path,
    model_exists: bool,
) {
    let existing_mmproj = model
        .mmproj_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    if let Some(mmproj_str) = existing_mmproj {
        let mmproj_path = PathBuf::from(&mmproj_str);
        let exists = tokio::fs::metadata(&mmproj_path)
            .await
            .is_ok_and(|m| m.is_file());
        if !exists {
            model.supports_vision = false;
            return;
        }
        let inspected =
            tokio::task::spawn_blocking(move || inspect_mmproj_file(&mmproj_path)).await;
        match inspected {
            Ok(Ok(meta)) if meta.has_vision_encoder => {}
            _ => {
                model.supports_vision = false;
            }
        }
        return;
    }

    if model.supports_vision {
        if model_exists
            && let Ok(Some(found)) = detect_companion_mmproj(model_path, None).await
            && found.has_vision_encoder
        {
            model.mmproj_path = Some(found.path);
            return;
        }
        model.supports_vision = false;
    }
}

async fn recompute_offload_entry(
    model: &ModelDescriptor,
    offload_plans: &mut HashMap<String, OffloadPlan>,
    hardware: Option<&HardwareProfile>,
) -> bool {
    let (Some(gguf), Some(hw)) = (model.gguf.as_ref(), hardware) else {
        return false;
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
        offload_plans.insert(model.id.clone(), plan);
        return true;
    }
    false
}

impl CoordinatorWorker {
    pub(crate) async fn resync_library_models(
        &mut self,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let mut models = self.repo.list_models().await.map_err(|e| e.to_string())?;
        let summary = resync_registered_models(
            &self.repo,
            &mut models,
            &mut self.offload_plans,
            self.hardware.as_ref(),
        )
        .await;
        self.sync_shared_offloads();
        let notice = if summary.inspected == 0 {
            "No local GGUF models to re-scan.".to_owned()
        } else if summary.updated > 0 {
            format!(
                "Re-scanned {} local models ({} updated).",
                summary.inspected, summary.updated
            )
        } else {
            format!(
                "Re-scanned {} local models — all up to date.",
                summary.inspected
            )
        };
        self.emit_models_updated(Some(notice), output).await
    }
}
