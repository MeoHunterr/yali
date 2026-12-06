use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::mpsc;
use yali_core::{
    BackendKind, BoxFuture, CancellationToken, CoreError, DownloadId, DownloadJob, DownloadState,
    EventSink, FitVerdict, HubModelDetails, HubModelSummary, InferenceProvider, InferenceRequest,
    ModelBrand, ModelCapability, ModelDescriptor, QuantFile, QuantOption, StorageRepository,
};
use yali_storage::SqliteRepository;

struct NoopProvider;

impl InferenceProvider for NoopProvider {
    fn kind(&self) -> BackendKind {
        BackendKind::LlamaServerLocal
    }

    fn health_check(&self) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async { Ok(()) })
    }

    fn list_models(&self) -> BoxFuture<'_, Result<Vec<ModelDescriptor>, CoreError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn stream_chat(
        &self,
        _request: InferenceRequest,
        _sink: Arc<dyn EventSink>,
        _cancel: CancellationToken,
    ) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async { Ok(()) })
    }
}

use crate::coordinator::CoordinatorHandle;
use crate::message::{
    BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent, StudioSettings, UiMessage,
};
use crate::state::AppState;

fn sample_details() -> HubModelDetails {
    let q4 = QuantOption {
        quant_label: "Q4_K_M".to_owned(),
        primary_and_shard_files: vec![QuantFile {
            filename: "qwen2.5-coder-7b-q4_k_m.gguf".to_owned(),
            size_bytes: 4_600_000_000,
            sha256: None,
        }],
        mmproj_file: None,
        total_bytes: 4_600_000_000,
        sha256_hashes: BTreeMap::new(),
        fit_verdict: FitVerdict::FitsInVram,
        estimated_vram_bytes: 5_100_000_000,
    };
    HubModelDetails {
        summary: HubModelSummary {
            repo_id: "bartowski/Qwen2.5-Coder-7B-GGUF".to_owned(),
            author: "bartowski".to_owned(),
            display_name: "Qwen2.5-Coder-7B-GGUF".to_owned(),
            downloads: 95_000,
            likes: 340,
            updated_at: Some("2026-12-01T00:00:00Z".to_owned()),
            parameter_label: Some("7B".to_owned()),
            architecture: Some("qwen2".to_owned()),
            capabilities: vec![ModelCapability::Coding],
            is_verified: true,
            brand_kind: ModelBrand::Bartowski,
        },
        context_length: Some(32_768),
        quant_options: vec![q4],
        readme_markdown: "# Qwen2.5 Coder".to_owned(),
    }
}

fn booted_state() -> (AppState, mpsc::UnboundedReceiver<CoordinatorCommand>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let mut state = AppState::with_command_channel(tx);
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Bootstrapped(
        Box::new(BootstrapSnapshot {
            conversations: Vec::new(),
            models: Vec::new(),
            offload_plans: Vec::new(),
            mmproj_sizes: Vec::new(),
            hardware: None,
            settings: StudioSettings::default(),
            downloads: Vec::new(),
            hf_token: None,
            llama_binary_available: true,
            prompt_presets: Vec::new(),
            sampling_profiles: Vec::new(),
            storage_warning: None,
        }),
    )));
    (state, rx)
}

#[test]
fn duplicate_hub_download_is_blocked_while_active_or_paused() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_state();
    let repo_id = "bartowski/Qwen2.5-Coder-7B-GGUF".to_owned();
    let _ = state.update(UiMessage::Coordinator(
        CoordinatorEvent::HubModelDetailsLoaded(Box::new(sample_details())),
    ));

    let _ = state.update(UiMessage::HubStartDownload {
        repo_id: repo_id.clone(),
        quant_label: "Q4_K_M".to_owned(),
    });
    assert_eq!(state.hub.downloads.len(), 1);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::StartHubDownload { .. }
    ));

    let _ = state.update(UiMessage::HubStartDownload {
        repo_id: repo_id.clone(),
        quant_label: "Q4_K_M".to_owned(),
    });
    assert_eq!(state.hub.downloads.len(), 1);
    assert!(rx.try_recv().is_err());

    let dl_id = state.hub.downloads[0].id.clone();
    let _ = state.update(UiMessage::PauseDownload(dl_id));
    let _ = rx.try_recv()?;

    let _ = state.update(UiMessage::HubStartDownload {
        repo_id,
        quant_label: "Q4_K_M".to_owned(),
    });
    assert_eq!(state.hub.downloads.len(), 1);
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn delete_model_clears_completed_hub_download_and_reenables_download() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_state();
    let repo_id = "bartowski/Qwen2.5-Coder-7B-GGUF";
    let quant_label = "Q4_K_M";
    let model_id = format!("{repo_id}:{quant_label}");

    let completed = DownloadJob {
        id: DownloadId::new("dl-done-1")?,
        repo_id: repo_id.to_owned(),
        quant_label: quant_label.to_owned(),
        target_dir: PathBuf::from("/models/bartowski--Qwen2.5-Coder-7B-GGUF"),
        files: vec![QuantFile {
            filename: "qwen2.5-coder-7b-q4_k_m.gguf".to_owned(),
            size_bytes: 4_600_000_000,
            sha256: None,
        }],
        downloaded_bytes: 4_600_000_000,
        total_bytes: 4_600_000_000,
        speed_bps: 0,
        eta_secs: Some(0),
        state: DownloadState::Completed,
        error: None,
        supports_reasoning: false,
        created_at_unix_ms: 1_000,
        updated_at_unix_ms: 2_000,
    };
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::DownloadUpdated(
        Box::new(completed),
    )));
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::ModelRegistered {
        model: ModelDescriptor {
            id: model_id.clone(),
            display_name: "Qwen2.5 Coder (Q4_K_M)".to_owned(),
            backend: BackendKind::LlamaServerLocal,
            location: "/models/bartowski--Qwen2.5-Coder-7B-GGUF/qwen2.5-coder-7b-q4_k_m.gguf"
                .to_owned(),
            gguf: None,
            mmproj_path: None,
            supports_reasoning: false,
            supports_vision: false,
        },
        offload_plan: None,
        mmproj_size_bytes: 0,
        notice: "Downloaded".to_owned(),
    }));
    assert!(state.hub.download_for(repo_id, quant_label).is_some());

    let _ = state.update(UiMessage::DeleteModel(model_id.clone()));
    assert!(state.models.is_empty());
    assert!(state.hub.download_for(repo_id, quant_label).is_none());
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::DeleteModel { model_id: id } if id == model_id
    ));
    Ok(())
}

#[tokio::test]
async fn coordinator_delete_model_removes_completed_download_from_sqlite() -> anyhow::Result<()> {
    let repo = SqliteRepository::open_in_memory()?;
    let model_id = "bartowski/Qwen2.5-Coder-7B-GGUF:Q4_K_M".to_owned();
    let dl_id = DownloadId::new("dl-coord-del")?;
    let completed = DownloadJob {
        id: dl_id.clone(),
        repo_id: "bartowski/Qwen2.5-Coder-7B-GGUF".to_owned(),
        quant_label: "Q4_K_M".to_owned(),
        target_dir: PathBuf::from("/models/qwen"),
        files: vec![QuantFile {
            filename: "qwen.gguf".to_owned(),
            size_bytes: 1_024,
            sha256: None,
        }],
        downloaded_bytes: 1_024,
        total_bytes: 1_024,
        speed_bps: 0,
        eta_secs: Some(0),
        state: DownloadState::Completed,
        error: None,
        supports_reasoning: false,
        created_at_unix_ms: 1_000,
        updated_at_unix_ms: 2_000,
    };
    repo.upsert_download(&completed).await?;
    repo.upsert_model(&ModelDescriptor {
        id: model_id.clone(),
        display_name: "Qwen (Q4_K_M)".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: "/models/qwen/qwen.gguf".to_owned(),
        gguf: None,
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: false,
    })
    .await?;

    let provider: Arc<dyn InferenceProvider> = Arc::new(NoopProvider);
    let handle = CoordinatorHandle::spawn_headless(repo.clone(), provider).await?;
    handle.cmd_tx.send(CoordinatorCommand::DeleteModel {
        model_id: model_id.clone(),
    })?;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    assert!(repo.get_model(&model_id).await?.is_none());
    assert!(repo.get_download(&dl_id).await?.is_none());
    let _ = StorageRepository::list_downloads(&repo)?;
    Ok(())
}
