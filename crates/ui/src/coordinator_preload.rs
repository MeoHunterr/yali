use std::sync::Arc;

use yali_backend::LlamaLaunchSpec;
use yali_core::{BackendKind, CancellationToken, KvCacheQuant, OffloadPlan};

use crate::coordinator::{CoordinatorWorker, OFFLOAD_KEY};
use crate::message::CoordinatorEvent;

pub(crate) struct LocalModelLoadRequest {
    pub model_id: String,
    pub ctx_size: u32,
    pub offload_plan: Option<OffloadPlan>,
    pub flash_attention: bool,
    pub kv_cache_quant: KvCacheQuant,
    pub vision_enabled: bool,
    pub load_seq: u64,
}

impl CoordinatorWorker {
    pub(crate) async fn load_local_model(
        &mut self,
        req: LocalModelLoadRequest,
    ) -> Result<(), String> {
        self.sync_engine_spec(
            req.ctx_size,
            req.flash_attention,
            req.kv_cache_quant,
            req.vision_enabled,
        );
        if let Some(plan) = req.offload_plan {
            self.offload_plans.insert(req.model_id.clone(), plan);
            self.sync_shared_offloads();
            let _ = self
                .repo
                .save_setting(OFFLOAD_KEY, &self.offload_plans)
                .await;
        }
        let Some(model) = self
            .repo
            .get_model(&req.model_id)
            .await
            .map_err(|e| e.to_string())?
            .filter(|m| m.backend == BackendKind::LlamaServerLocal)
        else {
            return Ok(());
        };
        let effective_ctx = model
            .gguf
            .as_ref()
            .map_or(req.ctx_size, |g| req.ctx_size.min(g.context_length.max(1)))
            .max(1);
        let plan = req
            .offload_plan
            .or_else(|| self.offload_plans.get(&model.id).copied());
        let spec = LlamaLaunchSpec::new(&model.location, effective_ctx, plan)
            .and_then(|s| {
                s.with_mmproj_if_enabled(
                    model.mmproj_path.as_deref(),
                    req.vision_enabled && model.is_vision_capable(),
                )
            })
            .map(|s| s.with_vram_saver(req.flash_attention, req.kv_cache_quant))
            .map_err(|e| e.to_string())?;
        self.spawn_local_model_boot(model.id, model.display_name, req.load_seq, spec)
            .await;
        Ok(())
    }

    async fn spawn_local_model_boot(
        &mut self,
        model_id: String,
        display_name: String,
        load_seq: u64,
        spec: LlamaLaunchSpec,
    ) {
        if let Some(prev) = self.startup_warm_cancel.take() {
            prev.cancel();
        }
        let tx = self.hub_events_tx.clone();
        let Some(unified) = &self.unified_provider else {
            let _ = tx
                .send(CoordinatorEvent::ModelLoadFinished {
                    model_id,
                    display_name,
                    load_seq,
                    error: None,
                })
                .await;
            return;
        };
        let cancel = CancellationToken::new();
        self.startup_warm_cancel = Some(cancel.clone());
        let manager = Arc::clone(unified.llama_manager());
        tokio::spawn(async move {
            let error = match manager.ensure_running(spec, &cancel).await {
                Ok(_) => None,
                Err(yali_core::CoreError::Cancelled) => return,
                Err(err) => Some(err.to_string()),
            };
            let _ = tx
                .send(CoordinatorEvent::ModelLoadFinished {
                    model_id,
                    display_name,
                    load_seq,
                    error,
                })
                .await;
        });
    }
}
