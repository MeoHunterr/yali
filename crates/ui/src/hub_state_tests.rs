use std::collections::BTreeMap;
use std::path::PathBuf;

use tokio::sync::mpsc;
use yali_core::{
    AppCommand, BackendKind, DownloadId, DownloadJob, DownloadState, FitVerdict, GpuDevice,
    GpuVendor, HardwareProfile, HubModelDetails, HubModelSummary, HubSortOrder, ModelBrand,
    ModelCapability, ModelDescriptor, QuantFile, QuantOption,
};

use crate::message::{
    ActiveView, BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent, HubSortOption,
    StudioSettings, UiMessage,
};
use crate::state::AppState;

const GIB: u64 = 1024 * 1024 * 1024;

fn sample_hw_8g() -> HardwareProfile {
    HardwareProfile {
        total_system_ram_bytes: 16 * GIB,
        available_system_ram_bytes: 12 * GIB,
        cpu_cores: 8,
        gpus: vec![GpuDevice {
            index: 0,
            name: "RTX 4060".to_owned(),
            vendor: GpuVendor::Nvidia,
            total_vram_bytes: 8 * GIB,
            free_vram_bytes: 7 * GIB,
        }],
    }
}

fn booted_hub_state() -> (AppState, mpsc::UnboundedReceiver<CoordinatorCommand>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let mut state = AppState::with_command_channel(tx);
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Bootstrapped(
        Box::new(BootstrapSnapshot {
            conversations: Vec::new(),
            models: Vec::new(),
            offload_plans: Vec::new(),
            mmproj_sizes: Vec::new(),
            hardware: Some(sample_hw_8g()),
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

fn sample_summaries() -> Vec<HubModelSummary> {
    vec![
        HubModelSummary {
            repo_id: "bartowski/Qwen2.5-Coder-7B-GGUF".to_owned(),
            author: "bartowski".to_owned(),
            display_name: "Qwen2.5-Coder-7B-GGUF".to_owned(),
            downloads: 95_000,
            likes: 340,
            updated_at: Some("2026-12-01T00:00:00Z".to_owned()),
            parameter_label: Some("7B".to_owned()),
            architecture: Some("qwen2".to_owned()),
            capabilities: vec![ModelCapability::Coding, ModelCapability::ToolUse],
            is_verified: true,
            brand_kind: ModelBrand::Bartowski,
        },
        HubModelSummary {
            repo_id: "unsloth/DeepSeek-R1-70B-GGUF".to_owned(),
            author: "unsloth".to_owned(),
            display_name: "DeepSeek-R1-70B-GGUF".to_owned(),
            downloads: 180_000,
            likes: 820,
            updated_at: Some("2026-12-03T00:00:00Z".to_owned()),
            parameter_label: Some("70B".to_owned()),
            architecture: Some("llama".to_owned()),
            capabilities: vec![ModelCapability::Reasoning],
            is_verified: true,
            brand_kind: ModelBrand::Unsloth,
        },
    ]
}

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
    let q8 = QuantOption {
        quant_label: "Q8_0".to_owned(),
        primary_and_shard_files: vec![QuantFile {
            filename: "qwen2.5-coder-7b-q8_0.gguf".to_owned(),
            size_bytes: 8_100_000_000,
            sha256: None,
        }],
        mmproj_file: None,
        total_bytes: 8_100_000_000,
        sha256_hashes: BTreeMap::new(),
        fit_verdict: FitVerdict::PartialGpuOffload,
        estimated_vram_bytes: 6_200_000_000,
    };
    HubModelDetails {
        summary: sample_summaries().remove(0),
        context_length: Some(32_768),
        quant_options: vec![q4, q8],
        readme_markdown: "# Qwen2.5 Coder\n\nFast local coding model.".to_owned(),
    }
}

#[test]
fn hub_search_debounce_results_arrival_and_fits_device_filtering() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_hub_state();
    let _ = state.update(UiMessage::SwitchView(ActiveView::ModelSearch));
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::Core(AppCommand::SearchHub { .. })
    ));

    let _ = state.update(UiMessage::HubSearchQueryChanged("qwen".to_owned()));
    let rev_one = state.hub.search_revision;
    let _ = state.update(UiMessage::HubSearchQueryChanged("qwen2.5".to_owned()));
    let rev_two = state.hub.search_revision;
    let _ = state.update(UiMessage::HubSearchDebounceFired(rev_one));
    assert!(rx.try_recv().is_err());

    let _ = state.update(UiMessage::HubSearchDebounceFired(rev_two));
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::Core(AppCommand::SearchHub { query }) if query.query == "qwen2.5"
    ));

    let current = state.hub.current_query();
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::HubSearchResults {
        query: current,
        results: sample_summaries(),
    }));
    assert!(!state.hub.search_loading);
    assert_eq!(state.hub.visible_results(state.hardware.as_ref()).len(), 2);

    let _ = state.update(UiMessage::HubFitsDeviceToggled(true));
    let fitted = state.hub.visible_results(state.hardware.as_ref());
    assert_eq!(fitted.len(), 1);
    assert_eq!(fitted[0].repo_id, "bartowski/Qwen2.5-Coder-7B-GGUF");
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::Core(AppCommand::SearchHub { query }) if query.fits_device_only
    ));

    let _ = state.update(UiMessage::HubCapabilityToggled(ModelCapability::Reasoning));
    assert!(
        state
            .hub
            .visible_results(state.hardware.as_ref())
            .is_empty()
    );
    let _ = state.update(UiMessage::HubSortChanged(HubSortOption(
        HubSortOrder::MostDownloads,
    )));
    assert_eq!(state.hub.sort_order, HubSortOrder::MostDownloads);
    Ok(())
}

#[test]
fn hub_inspector_loads_details_selects_quant_and_starts_download() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_hub_state();
    let repo_id = "bartowski/Qwen2.5-Coder-7B-GGUF".to_owned();

    let _ = state.update(UiMessage::HubSelectModel(repo_id.clone()));
    assert!(state.hub.details_loading);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::Core(AppCommand::InspectHubModel { repo_id: id }) if id == repo_id
    ));

    let _ = state.update(UiMessage::Coordinator(
        CoordinatorEvent::HubModelDetailsLoaded(Box::new(sample_details())),
    ));
    assert!(!state.hub.details_loading);
    assert_eq!(state.hub.selected_quant_label.as_deref(), Some("Q4_K_M"));
    assert!(state.hub.readme_markdown.is_some());

    let _ = state.update(UiMessage::HubSelectQuant("Q8_0".to_owned()));
    assert_eq!(
        state.hub.selected_quant().map(|q| q.quant_label.as_str()),
        Some("Q8_0")
    );

    let _ = state.update(UiMessage::HubStartDownload {
        repo_id: repo_id.clone(),
        quant_label: "Q8_0".to_owned(),
    });
    assert!(state.hub.download_drawer_open);
    assert_eq!(state.hub.downloads.len(), 1);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::StartHubDownload { option, .. } if option.quant_label == "Q8_0"
    ));
    Ok(())
}

fn sample_active_download(id: DownloadId) -> DownloadJob {
    DownloadJob {
        id,
        repo_id: "bartowski/Qwen2.5-Coder-7B-GGUF".to_owned(),
        quant_label: "Q4_K_M".to_owned(),
        target_dir: PathBuf::from("/models/qwen"),
        files: vec![QuantFile {
            filename: "qwen.gguf".to_owned(),
            size_bytes: 4_000_000_000,
            sha256: None,
        }],
        downloaded_bytes: 1_500_000_000,
        total_bytes: 4_000_000_000,
        speed_bps: 50_000_000,
        eta_secs: Some(50),
        state: DownloadState::Downloading,
        error: None,
        supports_reasoning: false,
        created_at_unix_ms: 1_700_000_000_000,
        updated_at_unix_ms: 1_700_000_001_000,
    }
}

#[test]
fn download_progress_pause_resume_cancel_and_settings_transitions() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_hub_state();
    let dl_id = DownloadId::new("dl-live-1")?;
    let job = sample_active_download(dl_id.clone());

    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::DownloadUpdated(
        Box::new(job.clone()),
    )));
    assert_eq!(state.hub.active_download_count(), 1);
    assert_eq!(state.hub.downloads[0].downloaded_bytes, 1_500_000_000);

    let _ = state.update(UiMessage::PauseDownload(dl_id.clone()));
    assert_eq!(state.hub.downloads[0].state, DownloadState::Paused);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::Core(AppCommand::PauseDownload { download_id }) if download_id == dl_id
    ));

    let _ = state.update(UiMessage::ResumeDownload(dl_id.clone()));
    assert_eq!(state.hub.downloads[0].state, DownloadState::Queued);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::Core(AppCommand::ResumeDownload { download_id }) if download_id == dl_id
    ));

    let _ = state.update(UiMessage::CancelDownload(dl_id.clone()));
    assert_eq!(state.hub.downloads[0].state, DownloadState::Cancelled);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::Core(AppCommand::CancelDownload { download_id }) if download_id == dl_id
    ));

    let model_id = format!("{}:{}", job.repo_id, job.quant_label);
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::ModelRegistered {
        model: ModelDescriptor {
            id: model_id.clone(),
            display_name: "Qwen2.5 Coder (Q4_K_M)".to_owned(),
            backend: BackendKind::LlamaServerLocal,
            location: "/models/qwen/qwen.gguf".to_owned(),
            gguf: None,
            mmproj_path: None,
            supports_reasoning: false,
            supports_vision: false,
        },
        offload_plan: None,
        mmproj_size_bytes: 0,
        notice: "Downloaded".to_owned(),
    }));
    let _ = state.update(UiMessage::OpenDownloadedInChat(model_id.clone()));
    assert_eq!(state.active_view, ActiveView::Chat);
    assert_eq!(state.active_model_id.as_deref(), Some(model_id.as_str()));
    Ok(())
}

#[test]
fn hub_settings_dispatches_token_and_default_models_dir() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_hub_state();
    let _ = state.update(UiMessage::HfTokenInputChanged("hf_live_secret".to_owned()));
    let _ = state.update(UiMessage::DefaultModelsDirInputChanged(
        "/data/yali/models".to_owned(),
    ));
    let _ = state.update(UiMessage::SaveHubSettings);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::SaveHubSettings {
            hf_token: Some(t),
            default_models_dir,
        } if t == "hf_live_secret" && default_models_dir == "/data/yali/models"
    ));

    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::HubSettingsSaved {
        hf_token_configured: true,
        default_models_dir: "/data/yali/models".to_owned(),
        notice: "Saved".to_owned(),
    }));
    assert!(state.hub.hf_token_configured);
    assert_eq!(state.settings.default_models_dir, "/data/yali/models");
    Ok(())
}

#[test]
fn grouped_browse_recommendations_expand_and_collapse_cleanly() -> anyhow::Result<()> {
    let (mut state, _rx) = booted_hub_state();
    let specs = [
        ("Qwen3-4B-GGUF", "4B", "qwen2"),
        ("Llama-3.1-8B-GGUF", "8B", "llama"),
        ("gemma-3-4b-GGUF", "4B", "gemma"),
        ("Mistral-7B-GGUF", "7B", "mistral"),
        ("Phi-4-mini-3.8B-GGUF", "3.8B", "phi3"),
    ];
    let models = specs
        .into_iter()
        .enumerate()
        .map(|(i, (name, p, arch))| HubModelSummary {
            repo_id: format!("bartowski/{name}"),
            author: "bartowski".to_owned(),
            display_name: name.to_owned(),
            downloads: 50_000 + (i as u64) * 1_000,
            likes: 200,
            updated_at: Some("2026-12-04T00:00:00Z".to_owned()),
            parameter_label: Some(p.to_owned()),
            architecture: Some(arch.to_owned()),
            capabilities: vec![ModelCapability::Coding],
            is_verified: true,
            brand_kind: ModelBrand::Bartowski,
        })
        .chain([HubModelSummary {
            repo_id: "alice/Community-7B-GGUF".to_owned(),
            author: "alice".to_owned(),
            display_name: "Community-7B-GGUF".to_owned(),
            downloads: 5_000,
            likes: 12,
            updated_at: None,
            parameter_label: Some("7B".to_owned()),
            architecture: None,
            capabilities: Vec::new(),
            is_verified: false,
            brand_kind: ModelBrand::Community,
        }])
        .collect();

    let query = state.hub.current_query();
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::HubSearchResults {
        query,
        results: models,
    }));

    let (collapsed, total_rec, rest) = state.hub.grouped_browse_results(state.hardware.as_ref());
    assert_eq!(collapsed.len(), 3);
    assert_eq!(total_rec, 5);
    assert_eq!(rest.len(), 3);

    let _ = state.update(UiMessage::HubToggleRecommendationsExpanded);
    let (expanded, _, rest_after) = state.hub.grouped_browse_results(state.hardware.as_ref());
    assert_eq!(expanded.len(), 5);
    assert_eq!(rest_after.len(), 1);
    assert_eq!(rest_after[0].repo_id, "alice/Community-7B-GGUF");
    Ok(())
}
