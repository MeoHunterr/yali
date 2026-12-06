use tokio::sync::mpsc;
use yali_core::{
    AppCommand, BackendKind, GgufMetadata, ModelDescriptor, SamplingProfile, SystemPromptPreset,
};

use crate::layout_state::{NAV_TABS, model_badge, shortcut_message};
use crate::message::{
    ActiveView, BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent, LibraryTab, ModelChoice,
    StudioSettings, UiMessage,
};
use crate::state::AppState;

fn layout_models() -> Vec<ModelDescriptor> {
    vec![
        ModelDescriptor {
            id: "llama-q4".to_owned(),
            display_name: "Llama 3 8B".to_owned(),
            backend: BackendKind::LlamaServerLocal,
            location: "/models/llama.gguf".to_owned(),
            gguf: Some(GgufMetadata {
                architecture: "llama".to_owned(),
                parameter_count: 8_000_000_000,
                quantization: "Q4_K_M".to_owned(),
                block_count: 32,
                context_length: 8192,
                file_size_bytes: 4_800_000_000,
                kv_head_count: None,
                kv_key_length: None,
                kv_value_length: None,
            }),
            mmproj_path: None,
            supports_reasoning: false,
            supports_vision: false,
        },
        ModelDescriptor {
            id: "qwen-ollama".to_owned(),
            display_name: "Qwen 2.5".to_owned(),
            backend: BackendKind::Ollama,
            location: "http://127.0.0.1:11434".to_owned(),
            gguf: None,
            mmproj_path: None,
            supports_reasoning: true,
            supports_vision: false,
        },
    ]
}

fn layout_boot() -> (AppState, mpsc::UnboundedReceiver<CoordinatorCommand>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let mut state = AppState::with_command_channel(tx);
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Bootstrapped(
        Box::new(BootstrapSnapshot {
            conversations: Vec::new(),
            models: layout_models(),
            offload_plans: Vec::new(),
            mmproj_sizes: Vec::new(),
            hardware: None,
            settings: StudioSettings {
                auto_load_last_model: true,
                last_used_model_id: Some("llama-q4".to_owned()),
                ..StudioSettings::default()
            },
            downloads: Vec::new(),
            hf_token: None,
            llama_binary_available: true,
            prompt_presets: SystemPromptPreset::builtin_presets(),
            sampling_profiles: SamplingProfile::builtin_profiles(),
            storage_warning: None,
        }),
    )));
    (state, rx)
}

fn drain(rx: &mut mpsc::UnboundedReceiver<CoordinatorCommand>) -> Vec<CoordinatorCommand> {
    let mut out = Vec::new();
    while let Ok(cmd) = rx.try_recv() {
        out.push(cmd);
    }
    out
}

#[test]
fn keyboard_shortcuts_map_to_layout_messages() {
    assert!(matches!(
        shortcut_message(Some('b'), false, ActiveView::Chat),
        Some(UiMessage::ToggleConversations)
    ));
    assert!(matches!(
        shortcut_message(Some('i'), false, ActiveView::Chat),
        Some(UiMessage::ToggleInspector)
    ));
    assert!(matches!(
        shortcut_message(Some('l'), false, ActiveView::Chat),
        Some(UiMessage::ToggleModelSwitcher)
    ));
    assert!(matches!(
        shortcut_message(Some('r'), false, ActiveView::Chat),
        Some(UiMessage::ReloadLastModel)
    ));
    assert!(matches!(
        shortcut_message(Some('n'), false, ActiveView::Chat),
        Some(UiMessage::NewChat)
    ));
    assert!(matches!(
        shortcut_message(Some('n'), false, ActiveView::Settings),
        Some(UiMessage::NewChat)
    ));
    assert!(matches!(
        shortcut_message(Some('e'), true, ActiveView::Settings),
        Some(UiMessage::EjectModel)
    ));
    for key in ['b', 'i', 'l', 'r'] {
        assert!(shortcut_message(Some(key), false, ActiveView::Settings).is_none());
    }
    assert!(shortcut_message(Some('e'), false, ActiveView::Chat).is_none());
    assert!(shortcut_message(Some('x'), false, ActiveView::Chat).is_none());
    assert!(shortcut_message(None, false, ActiveView::Chat).is_none());
}

#[test]
fn conversations_drawer_and_parameters_column_toggle() {
    let (mut state, _rx) = layout_boot();
    assert!(state.layout.conversations_open);
    assert!(!state.layout.inspector_open);

    let _ = state.update(UiMessage::ToggleConversations);
    assert!(!state.layout.conversations_open);
    let _ = state.update(UiMessage::SwitchView(ActiveView::Library));
    assert!(!state.layout.conversations_open);
    let _ = state.update(UiMessage::ToggleConversations);
    assert!(state.layout.conversations_open);

    let _ = state.update(UiMessage::ToggleInspector);
    assert!(state.layout.inspector_open);
    let _ = state.update(UiMessage::ToggleInspector);
    assert!(!state.layout.inspector_open);
}

#[test]
fn model_switcher_opens_from_any_view_and_closes_on_selection() {
    let (mut state, mut rx) = layout_boot();
    let _ = state.update(UiMessage::SwitchView(ActiveView::Server));
    let _ = state.update(UiMessage::ToggleModelSwitcher);
    assert_eq!(state.active_view, ActiveView::Chat);
    assert!(state.layout.model_switcher_open);

    let _ = state.update(UiMessage::EscapePressed);
    assert!(!state.layout.model_switcher_open);

    let _ = state.update(UiMessage::ToggleModelSwitcher);
    assert!(state.layout.model_switcher_open);
    let _ = state.update(UiMessage::ToggleModelSwitcher);
    assert!(!state.layout.model_switcher_open);

    let _ = state.update(UiMessage::ToggleModelSwitcher);
    let choice = ModelChoice::from_descriptor(&layout_models()[1]);
    drain(&mut rx);
    let _ = state.update(UiMessage::SelectActiveModel(choice));
    assert!(!state.layout.model_switcher_open);
    assert_eq!(state.active_model_id.as_deref(), Some("qwen-ollama"));
    assert!(drain(&mut rx).iter().any(|cmd| matches!(
        cmd,
        CoordinatorCommand::SaveActiveModel { model_id: Some(id) } if id == "qwen-ollama"
    )));

    let _ = state.update(UiMessage::ToggleModelSwitcher);
    let _ = state.update(UiMessage::CloseModelSwitcher);
    assert!(!state.layout.model_switcher_open);
    let _ = state.update(UiMessage::ToggleModelSwitcher);
    let _ = state.update(UiMessage::SwitchView(ActiveView::ModelSearch));
    assert!(!state.layout.model_switcher_open);
}

#[test]
fn eject_and_reload_last_model_round_trip() {
    let (mut state, mut rx) = layout_boot();
    assert_eq!(
        state.active_model().map(model_badge).as_deref(),
        Some("Q4_K_M")
    );
    drain(&mut rx);

    let _ = state.update(UiMessage::ToggleModelSwitcher);
    let _ = state.update(UiMessage::EjectModel);
    assert!(state.active_model_id.is_none());
    assert!(!state.layout.model_switcher_open);
    assert_eq!(
        state.reloadable_model().map(|m| m.id.as_str()),
        Some("llama-q4")
    );
    assert!(
        drain(&mut rx)
            .iter()
            .any(|cmd| matches!(cmd, CoordinatorCommand::Core(AppCommand::UnloadModel)))
    );

    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::ModelsUpdated {
        models: layout_models(),
        offload_plans: Vec::new(),
        mmproj_sizes: Vec::new(),
        notice: None,
    }));
    assert!(
        state.active_model_id.is_none(),
        "model refresh must not silently reload an ejected model"
    );

    let _ = state.update(UiMessage::ReloadLastModel);
    assert_eq!(state.active_model_id.as_deref(), Some("llama-q4"));
    assert!(state.reloadable_model().is_none());
    assert!(state.layout.ejected_model_id.is_none());

    let _ = state.update(UiMessage::EjectModel);
    let _ = state.update(UiMessage::EjectModel);
    assert_eq!(state.layout.ejected_model_id.as_deref(), Some("llama-q4"));
}

#[test]
fn escape_follows_strict_overlay_edit_toast_stream_priority() {
    let (mut state, mut rx) = layout_boot();
    state.set_prompt_text("hello");
    let _ = state.update(UiMessage::SubmitPrompt);
    assert!(state.is_streaming());
    drain(&mut rx);

    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Error(
        "temp error".to_owned(),
    )));
    state.studio.editing_message_id = state.active_entries.first().map(|e| e.message.id.clone());
    state.hub.download_drawer_open = true;
    state.layout.model_switcher_open = true;

    let _ = state.update(UiMessage::EscapePressed);
    assert!(!state.layout.model_switcher_open && state.hub.download_drawer_open);

    let _ = state.update(UiMessage::EscapePressed);
    assert!(!state.hub.download_drawer_open && state.studio.editing_message_id.is_some());

    let _ = state.update(UiMessage::EscapePressed);
    assert!(state.studio.editing_message_id.is_none() && state.toast_for_active_view().is_some());

    let _ = state.update(UiMessage::EscapePressed);
    assert!(state.toast_for_active_view().is_none() && state.is_streaming());

    let _ = state.update(UiMessage::EscapePressed);
    assert!(!state.is_streaming());
    assert!(drain(&mut rx).iter().any(|cmd| matches!(
        cmd,
        CoordinatorCommand::Core(AppCommand::CancelGeneration { .. })
    )));
}

#[test]
fn top_bar_tabs_switch_views_and_trigger_hub_search() {
    let (mut state, mut rx) = layout_boot();
    assert_eq!(state.active_view, ActiveView::Chat);
    drain(&mut rx);

    for target in NAV_TABS {
        let _ = state.update(UiMessage::SwitchView(target));
        assert_eq!(state.active_view, target);
    }
    let _ = state.update(UiMessage::SwitchView(ActiveView::ModelSearch));
    assert!(
        drain(&mut rx)
            .iter()
            .any(|cmd| matches!(cmd, CoordinatorCommand::Core(AppCommand::SearchHub { .. })))
    );

    let _ = state.update(UiMessage::ToggleDownloadDrawer);
    assert!(state.hub.download_drawer_open);
    let _ = state.update(UiMessage::SelectLibraryTab(LibraryTab::Downloads));
    assert!(!state.hub.download_drawer_open);
    assert_eq!(state.hub.library_tab, LibraryTab::Downloads);
    let _ = state.update(UiMessage::SwitchView(ActiveView::Settings));
    assert_eq!(state.active_view, ActiveView::Settings);

    let _ = state.update(UiMessage::NewChat);
    assert_eq!(state.active_view, ActiveView::Chat);
}

#[test]
fn cold_start_defaults_keep_model_unloaded_and_preserve_reload_pill() {
    let defaults = StudioSettings::default();
    assert!(!defaults.auto_load_last_model);
    assert!(defaults.eject_model_on_exit);

    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut state = AppState::with_command_channel(tx);
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Bootstrapped(
        Box::new(BootstrapSnapshot {
            conversations: Vec::new(),
            models: layout_models(),
            offload_plans: Vec::new(),
            mmproj_sizes: Vec::new(),
            hardware: None,
            settings: StudioSettings {
                last_used_model_id: Some("qwen-ollama".to_owned()),
                ..StudioSettings::default()
            },
            downloads: Vec::new(),
            hf_token: None,
            llama_binary_available: true,
            prompt_presets: Vec::new(),
            sampling_profiles: Vec::new(),
            storage_warning: None,
        }),
    )));
    assert!(state.active_model_id.is_none());
    assert_eq!(
        state.reloadable_model().map(|m| m.id.as_str()),
        Some("qwen-ollama")
    );

    let _ = state.update(UiMessage::ReloadLastModel);
    assert_eq!(state.active_model_id.as_deref(), Some("qwen-ollama"));
    assert!(state.active_params().thinking_enabled);
    drain(&mut rx);

    let _ = state.update(UiMessage::SetAutoLoadLastModel(true));
    let _ = state.update(UiMessage::SetEjectModelOnExit(false));
    assert!(state.settings.auto_load_last_model);
    assert!(!state.settings.eject_model_on_exit);
    assert!(drain(&mut rx).iter().any(|cmd| matches!(
        cmd,
        CoordinatorCommand::SaveLifecycleSettings {
            auto_load_last_model: true,
            eject_model_on_exit: false,
        }
    )));

    let _ = state.update(UiMessage::WindowCloseRequested);
    assert!(
        drain(&mut rx)
            .iter()
            .any(|cmd| matches!(cmd, CoordinatorCommand::ShutdownForExit))
    );
}
