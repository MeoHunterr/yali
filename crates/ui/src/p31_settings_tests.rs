use tokio::sync::mpsc;
use yali_core::{
    BackendKind, Conversation, ConversationId, GenerationParams, GgufMetadata, GpuDevice,
    GpuVendor, HardwareProfile, KvCacheQuant, ModelDescriptor,
};
use yali_hub::is_newer_semver;
use yali_storage::SqliteRepository;

use crate::coordinator::SETTINGS_KEY;
use crate::message::{
    BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent, PendingConfirm, SettingsAction,
    StudioSettings, UiMessage,
};
use crate::settings_types::{
    ChatFontScale, ContextLengthPolicy, ImageDimensionLimit, MemoryGuardrailMode,
    MessageLayoutStyle,
};
use crate::state::AppState;
use crate::views::settings::matching_settings_card_ids;

const GIB: u64 = 1024 * 1024 * 1024;

fn sample_hw_8gb() -> HardwareProfile {
    HardwareProfile {
        total_system_ram_bytes: 16 * GIB,
        available_system_ram_bytes: 12 * GIB,
        cpu_cores: 8,
        gpus: vec![GpuDevice {
            index: 0,
            name: "RTX 3070".to_owned(),
            vendor: GpuVendor::Nvidia,
            total_vram_bytes: 8 * GIB,
            free_vram_bytes: 7 * GIB,
        }],
    }
}

fn booted_settings_state() -> (AppState, mpsc::UnboundedReceiver<CoordinatorCommand>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let mut state = AppState::with_command_channel(tx);
    let huge_model = ModelDescriptor {
        id: "huge-70b".to_owned(),
        display_name: "Huge 70B".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: "/models/huge-70b.gguf".to_owned(),
        gguf: Some(GgufMetadata {
            architecture: "llama".to_owned(),
            parameter_count: 70_000_000_000,
            context_length: 32_768,
            block_count: 80,
            quantization: "Q4_K_M".to_owned(),
            file_size_bytes: 42 * GIB,
            kv_head_count: Some(8),
            kv_key_length: Some(128),
            kv_value_length: Some(128),
        }),
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: false,
    };
    let conv_id = ConversationId::new("conv-settings-1").unwrap_or_else(|_| unreachable!());
    let conv = Conversation {
        id: conv_id,
        title: "Test Chat".to_owned(),
        model_id: None,
        params: GenerationParams::default(),
        messages: Vec::new(),
        active_leaf_id: None,
        created_at_unix_ms: 1,
        updated_at_unix_ms: 1,
    };
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Bootstrapped(
        Box::new(BootstrapSnapshot {
            conversations: vec![conv],
            models: vec![huge_model],
            offload_plans: Vec::new(),
            mmproj_sizes: Vec::new(),
            hardware: Some(sample_hw_8gb()),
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
fn legacy_studio_settings_json_upgrades_with_safe_defaults() -> anyhow::Result<()> {
    let legacy_json = serde_json::json!({
        "llama_binary_path": "/usr/local/bin/llama-server",
        "ollama_url": "http://127.0.0.1:11434",
        "openai_url": "https://api.openai.com/v1",
        "openai_api_key": null,
        "active_model_id": null
    });
    let upgraded: StudioSettings = serde_json::from_value(legacy_json)?;
    assert!(upgraded.auto_open_downloads_popover);
    assert!(upgraded.always_show_preload_panel);
    assert!(upgraded.confirm_before_delete);
    assert_eq!(upgraded.chat_font_scale, ChatFontScale::Default);
    assert_eq!(upgraded.message_layout_style, MessageLayoutStyle::Bubble);
    assert_eq!(upgraded.default_context_length, 4096);
    assert_eq!(upgraded.memory_guardrail, MemoryGuardrailMode::Balanced);
    assert_eq!(upgraded.idle_ttl_minutes, 30);
    assert!(!upgraded.idle_ttl_enabled);
    Ok(())
}

#[tokio::test]
async fn studio_settings_roundtrips_sqlite_across_restart() -> anyhow::Result<()> {
    let dir = std::env::temp_dir().join(format!(
        "yali-verify-p31-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir)?;
    let db_path = dir.join("yali.db");

    let custom = StudioSettings {
        auto_open_downloads_popover: false,
        always_show_preload_panel: false,
        confirm_before_delete: false,
        chat_font_scale: ChatFontScale::Large,
        message_layout_style: MessageLayoutStyle::Block,
        expand_chat_full_width: true,
        auto_scroll_while_generating: false,
        expand_reasoning_by_default: true,
        auto_collapse_reasoning_on_answer: false,
        render_markdown_by_default: false,
        show_message_telemetry: false,
        context_length_policy: ContextLengthPolicy::ModelMaximum,
        default_context_length: 16_384,
        default_system_prompt: "Be concise.".to_owned(),
        default_temperature: 0.45,
        default_top_p: 0.9,
        default_min_p: 0.08,
        default_thinking_enabled: false,
        max_image_dimension: ImageDimensionLimit::Px1024,
        idle_ttl_enabled: true,
        idle_ttl_minutes: 15,
        cpu_threads: Some(6),
        default_flash_attention: true,
        default_kv_cache_quant: KvCacheQuant::Q8_0,
        memory_guardrail: MemoryGuardrailMode::Strict,
        auto_start_api_server: true,
        openai_api_key: Some("sk-secret-key".to_owned()),
        ..StudioSettings::default()
    };
    assert!(!format!("{custom:?}").contains("sk-secret-key"));

    {
        let repo = SqliteRepository::connect(&db_path).await?;
        repo.save_setting(SETTINGS_KEY, &custom).await?;
    }
    {
        let reopened = SqliteRepository::connect(&db_path).await?;
        let loaded = reopened
            .load_setting::<StudioSettings>(SETTINGS_KEY)
            .await?
            .ok_or_else(|| anyhow::anyhow!("missing persisted studio_settings"))?;
        assert_eq!(loaded, custom);
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn settings_search_filter_matches_expected_cards_across_categories() {
    assert!(matching_settings_card_ids("ttl").contains(&"lifecycle_ttl"));
    assert!(matching_settings_card_ids("font").contains(&"typography"));
    assert!(matching_settings_card_ids("guardrail").contains(&"memory_guardrail"));
    assert!(matching_settings_card_ids("token").contains(&"hf_integration"));
    assert!(matching_settings_card_ids("nonexistent-xyz").is_empty());

    assert!(is_newer_semver("0.3.3", "0.3.4"));
    assert!(is_newer_semver("0.3.3", "0.4.0"));
    assert!(!is_newer_semver("0.3.3", "0.3.3"));
    assert!(!is_newer_semver("0.3.3", "0.2.9"));
}

#[test]
fn strict_guardrail_preload_skip_and_confirm_toggle_work_end_to_end() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_settings_state();

    // Strict guardrail blocks 42 GiB model on 8 GB VRAM + 12 GB RAM.
    let _ = state.update(UiMessage::Settings(SettingsAction::SetMemoryGuardrail(
        MemoryGuardrailMode::Strict,
    )));
    let _ = state.update(UiMessage::Settings(SettingsAction::SetAlwaysShowPreload(
        false,
    )));
    while rx.try_recv().is_ok() {}

    let _ = state.update(UiMessage::SelectPreloadModel("huge-70b".to_owned()));
    assert!(
        state.preload.draft.is_none(),
        "preload panel should be skipped"
    );
    assert!(
        state
            .toast
            .as_ref()
            .is_some_and(|t| t.message.contains("Strict memory guardrail")),
        "strict guardrail must block oversized model load"
    );

    // Turning off confirm_before_delete deletes conversation immediately.
    let conv_id = state.conversations[0].id.clone();
    let _ = state.update(UiMessage::Settings(SettingsAction::SetConfirmBeforeDelete(
        false,
    )));
    let _ = state.update(UiMessage::RequestConfirm(
        PendingConfirm::DeleteConversation(conv_id),
    ));
    assert!(state.pending_confirm.is_none());
    assert!(state.conversations.is_empty());

    // Reset defaults restores preferences while preserving paths.
    state.settings.llama_binary_path = "/custom/llama-server".to_owned();
    let _ = state.update(UiMessage::Settings(SettingsAction::ResetDefaults));
    assert_eq!(state.settings.llama_binary_path, "/custom/llama-server");
    assert_eq!(
        state.settings.memory_guardrail,
        MemoryGuardrailMode::Balanced
    );
    assert!(state.settings.confirm_before_delete);
    assert!(state.settings.always_show_preload_panel);

    let minimal: StudioSettings = serde_json::from_str("{}")?;
    assert_eq!(minimal, StudioSettings::default());
    Ok(())
}
