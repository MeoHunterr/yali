use tokio::sync::mpsc;
use yali_core::{
    ApiRequestLog, ApiServerStatus, AppCommand, BackendKind, EngineBackend, EngineInstallPhase,
    EngineInstallProgress, GpuDevice, GpuVendor, HardwareProfile, ModelDescriptor,
};

use crate::message::{
    ActiveView, BootstrapSnapshot, CoordinatorCommand, CoordinatorEvent, FilePickerTarget,
    StudioSettings, UiMessage,
};
use crate::state::AppState;

fn unconfigured_boot_state() -> (AppState, mpsc::UnboundedReceiver<CoordinatorCommand>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let mut state = AppState::with_command_channel(tx);
    let hw = HardwareProfile {
        total_system_ram_bytes: 32 * 1024 * 1024 * 1024,
        available_system_ram_bytes: 20 * 1024 * 1024 * 1024,
        cpu_cores: 8,
        gpus: vec![GpuDevice {
            index: 0,
            name: "AMD Radeon RX 7900".to_owned(),
            vendor: GpuVendor::Amd,
            total_vram_bytes: 24 * 1024 * 1024 * 1024,
            free_vram_bytes: 20 * 1024 * 1024 * 1024,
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
            llama_binary_available: false,
            prompt_presets: Vec::new(),
            sampling_profiles: Vec::new(),
            storage_warning: None,
        }),
    )));
    (state, rx)
}

#[test]
fn engine_auto_installer_transitions_from_onboarding_to_ready() -> anyhow::Result<()> {
    let (mut state, mut rx) = unconfigured_boot_state();
    assert!(!state.server.engine_configured);
    assert_eq!(state.server.engine_backend.0, EngineBackend::Vulkan);

    let _ = state.update(UiMessage::EngineBackendSelected(EngineBackend::Cpu));
    assert_eq!(state.server.engine_backend.0, EngineBackend::Cpu);

    let _ = state.update(UiMessage::InstallEngine);
    assert!(state.server.is_installing_engine());
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::Core(AppCommand::InstallEngine {
            backend: Some(EngineBackend::Cpu)
        })
    ));

    let _ = state.update(UiMessage::Coordinator(
        CoordinatorEvent::EngineInstallUpdated(EngineInstallProgress {
            phase: EngineInstallPhase::Completed,
            release_tag: Some("b8123".to_owned()),
            asset_name: Some("llama-b8123-bin-ubuntu-x64.tar.gz".to_owned()),
            backend: EngineBackend::Cpu,
            downloaded_bytes: 32_000_000,
            total_bytes: Some(32_000_000),
            speed_bps: 0,
            installed_binary_path: Some("/opt/yali/engine/llama-server".to_owned()),
            version_output: Some("version: 8123".to_owned()),
            error: None,
        }),
    ));
    assert!(!state.server.is_installing_engine());
    assert!(state.server.engine_configured);
    assert_eq!(
        state.settings.llama_binary_path,
        "/opt/yali/engine/llama-server"
    );
    Ok(())
}

#[test]
fn model_server_tab_validates_port_toggles_server_and_records_logs() -> anyhow::Result<()> {
    let (mut state, mut rx) = unconfigured_boot_state();
    let _ = state.update(UiMessage::SwitchView(ActiveView::Server));
    assert_eq!(state.active_view, ActiveView::Server);

    let _ = state.update(UiMessage::ServerPortInputChanged("0".to_owned()));
    let _ = state.update(UiMessage::ToggleApiServer);
    assert!(state.toast_for_active_view().is_some());
    assert!(rx.try_recv().is_err());

    let _ = state.update(UiMessage::ServerPortInputChanged("11439".to_owned()));
    let _ = state.update(UiMessage::ServerApiKeyInputChanged("sk-local".to_owned()));
    let _ = state.update(UiMessage::ServerCorsToggled(false));
    assert_eq!(state.server.endpoint_url(), "http://127.0.0.1:11439/v1");

    let _ = state.update(UiMessage::ToggleApiServer);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::Core(AppCommand::StartApiServer { config })
            if config.port == 11439 && !config.enable_cors && config.api_key.as_deref() == Some("sk-local")
    ));

    let _ = state.update(UiMessage::Coordinator(
        CoordinatorEvent::ApiServerStatusChanged {
            status: ApiServerStatus {
                running: true,
                bind_addr: Some("127.0.0.1:11439".to_owned()),
                port: 11439,
                enable_cors: false,
                require_api_key: true,
            },
            notice: Some("Started".to_owned()),
        },
    ));
    assert!(state.server.status.running);
    assert!(!state.server.has_unapplied_changes());

    let _ = state.update(UiMessage::ServerCorsToggled(true));
    assert!(state.server.has_unapplied_changes());
    let _ = state.update(UiMessage::ServerCorsToggled(false));
    assert!(!state.server.has_unapplied_changes());

    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::ApiRequestLogged(
        ApiRequestLog {
            timestamp_unix_ms: 1_700_000_000_000,
            method: "POST".to_owned(),
            path: "/v1/chat/completions".to_owned(),
            model: Some("qwen2.5-7b".to_owned()),
            status: 200,
            latency_ms: 98,
            tokens_per_second: Some(84.2),
        },
    )));
    assert_eq!(state.server.logs.len(), 1);

    let _ = state.update(UiMessage::ToggleApiServer);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::Core(AppCommand::StopApiServer)
    ));
    let _ = state.update(UiMessage::ClearServerLogs);
    assert!(state.server.logs.is_empty());
    Ok(())
}

#[test]
fn contextual_engine_prompt_and_native_picker_targets_behave_consistently() -> anyhow::Result<()> {
    let (mut state, mut rx) = unconfigured_boot_state();
    assert!(state.settings.llama_binary_path.is_empty());
    assert!(!state.needs_local_engine_for_chat());

    state.models.push(ModelDescriptor {
        id: "ollama-qwen".to_owned(),
        display_name: "Ollama Qwen".to_owned(),
        backend: BackendKind::Ollama,
        location: "http://127.0.0.1:11434".to_owned(),
        gguf: None,
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: false,
    });
    state.active_model_id = Some("ollama-qwen".to_owned());
    assert!(!state.needs_local_engine_for_chat());

    state.models.push(ModelDescriptor {
        id: "local-gguf".to_owned(),
        display_name: "Local GGUF".to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: "/models/local.gguf".to_owned(),
        gguf: None,
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: false,
    });
    state.active_model_id = Some("local-gguf".to_owned());
    assert!(state.needs_local_engine_for_chat());

    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::PathPicked {
        target: FilePickerTarget::GgufMmproj,
        path: "/models/mmproj-f16.gguf".to_owned(),
    }));
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::PathPicked {
        target: FilePickerTarget::ModelsDirectory,
        path: "/data/models".to_owned(),
    }));
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::PathPicked {
        target: FilePickerTarget::LlamaBinary,
        path: "/usr/local/bin/llama-server".to_owned(),
    }));
    assert_eq!(state.studio.gguf_mmproj_input, "/models/mmproj-f16.gguf");
    assert_eq!(state.default_models_dir_input, "/data/models");
    assert_eq!(state.llama_binary_input, "/usr/local/bin/llama-server");

    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::PathPicked {
        target: FilePickerTarget::ChatAttachment {
            allow_images: false,
        },
        path: "/tmp/code.rs".to_owned(),
    }));
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::LoadAttachment { path } if path == "/tmp/code.rs"
    ));
    Ok(())
}

#[test]
fn model_server_rejects_shell_metachar_api_keys() {
    let (mut state, mut rx) = unconfigured_boot_state();
    let _ = state.update(UiMessage::SwitchView(ActiveView::Server));
    let _ = state.update(UiMessage::ServerPortInputChanged("11439".to_owned()));
    for bad in ["sk-$bad", "sk-`cmd`", "sk-\"quote", "sk-'quote", "sk-a b"] {
        let _ = state.update(UiMessage::ServerApiKeyInputChanged(bad.to_owned()));
        let _ = state.update(UiMessage::ToggleApiServer);
        assert!(
            state.toast_for_active_view().is_some(),
            "expected error for {bad}"
        );
        assert!(rx.try_recv().is_err(), "server must not start for {bad}");
    }
}
