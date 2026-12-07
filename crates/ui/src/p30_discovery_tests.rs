use tokio::sync::mpsc;
use yali_core::{
    GpuDevice, GpuVendor, HardwareProfile, HubModelSummary, ModelBrand, ModelCapability,
};
use yali_hub::ModelFamily;

use crate::message::{
    BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent, StudioSettings, UiMessage,
};
use crate::state::AppState;
use crate::views::widgets::elide_middle;

const GIB: u64 = 1024 * 1024 * 1024;

fn booted_state() -> (AppState, mpsc::UnboundedReceiver<CoordinatorCommand>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let mut state = AppState::with_command_channel(tx);
    let hw = HardwareProfile {
        total_system_ram_bytes: 32 * GIB,
        available_system_ram_bytes: 24 * GIB,
        cpu_cores: 16,
        gpus: vec![GpuDevice {
            index: 0,
            name: "NVIDIA GeForce RTX 3070".to_owned(),
            vendor: GpuVendor::Nvidia,
            total_vram_bytes: 8 * GIB,
            free_vram_bytes: 7_500_000_000,
        }],
    };
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Bootstrapped(
        Box::new(BootstrapSnapshot {
            conversations: Vec::new(),
            models: Vec::new(),
            offload_plans: Vec::new(),
            mmproj_sizes: Vec::new(),
            hardware: Some(hw),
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

fn summary(repo_id: &str, params: &str) -> HubModelSummary {
    let (author, name) = repo_id.split_once('/').unwrap_or(("bartowski", repo_id));
    HubModelSummary {
        repo_id: repo_id.to_owned(),
        author: author.to_owned(),
        display_name: name.to_owned(),
        downloads: 120_000,
        likes: 400,
        updated_at: Some("2026-12-06T00:00:00Z".to_owned()),
        parameter_label: Some(params.to_owned()),
        architecture: None,
        capabilities: vec![ModelCapability::Coding],
        is_verified: true,
        brand_kind: ModelBrand::Bartowski,
    }
}

#[test]
fn family_filter_chips_filter_and_toggle_cleanly() -> anyhow::Result<()> {
    let (mut state, _rx) = booted_state();
    let query = state.hub.current_query();
    let results = vec![
        summary("bartowski/Meta-Llama-3.1-8B-Instruct-GGUF", "8B"),
        summary("google/gemma-3-4b-it-GGUF", "4B"),
        summary("mistralai/Devstral-Small-7B-GGUF", "7B"),
        summary("Qwen/Qwen2.5-Coder-7B-Instruct-GGUF", "7B"),
    ];
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::HubSearchResults {
        query,
        results,
    }));
    assert_eq!(state.hub.cached_visible_results().len(), 4);

    let _ = state.update(UiMessage::HubFamilyFilterSelected(Some(ModelFamily::Gemma)));
    let gemma_only = state.hub.cached_visible_results();
    assert_eq!(gemma_only.len(), 1);
    assert_eq!(gemma_only[0].repo_id, "google/gemma-3-4b-it-GGUF");

    let _ = state.update(UiMessage::HubFamilyFilterSelected(Some(ModelFamily::Gemma)));
    assert_eq!(state.hub.family_filter, None);
    assert_eq!(state.hub.cached_visible_results().len(), 4);

    let _ = state.update(UiMessage::HubFamilyFilterSelected(Some(
        ModelFamily::Mistral,
    )));
    assert_eq!(state.hub.cached_visible_results().len(), 1);
    let _ = state.update(UiMessage::HubClearFilters);
    assert_eq!(state.hub.family_filter, None);
    Ok(())
}

#[test]
fn refresh_button_increments_seed_and_dispatches_cache_bypass() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_state();
    assert_eq!(state.hub.refresh_seed, 0);

    let _ = state.update(UiMessage::HubRefreshFeed);
    assert_eq!(state.hub.refresh_seed, 1);
    assert!(state.hub.search_loading);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::SearchHubWithOptions {
            refresh_seed: 1,
            bypass_cache: true,
            ..
        }
    ));

    let _ = state.update(UiMessage::HubRefreshFeed);
    assert_eq!(state.hub.refresh_seed, 2);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::SearchHubWithOptions {
            refresh_seed: 2,
            bypass_cache: true,
            ..
        }
    ));
    Ok(())
}

#[test]
fn inspector_elide_middle_keeps_short_quants_and_clips_long_filenames() {
    assert_eq!(elide_middle("Q4_K_M", 28), "Q4_K_M");
    let long = "Q4_K_M (Qwen3-30B-A3B-Instruct-2507-UD-Q4_K_XL)";
    let elided = elide_middle(long, 28);
    assert!(elided.chars().count() <= 28);
    assert!(elided.contains('…'));
    assert!(elided.starts_with("Q4_K_M"));
    assert!(elided.ends_with("Q4_K_XL)"));
}
