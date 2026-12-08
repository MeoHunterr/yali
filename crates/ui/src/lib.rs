pub mod app_icon;
pub mod brand_icons;
pub mod chat_types;
pub mod coordinator;
mod coordinator_bootstrap;
pub mod coordinator_clipboard;
mod coordinator_export;
mod coordinator_hub;
mod coordinator_lifecycle;
mod coordinator_messages;
mod coordinator_mmproj;
mod coordinator_model_meta;
mod coordinator_models;
mod coordinator_ops;
mod coordinator_picker;
mod coordinator_preload;
pub mod coordinator_resync;
pub mod coordinator_scan;
pub mod coordinator_server;
pub mod coordinator_settings;
mod coordinator_signal;
mod coordinator_studio;
mod coordinator_turns;
mod drop_paste;
mod events_state;
mod hub_actions;
pub mod hub_state;
mod icon_raster;
pub mod icons;
pub mod layout_state;
#[cfg(target_os = "linux")]
pub mod linux_desktop;
pub mod message;
mod message_debug;
mod message_types;
mod model_picker_state;
mod model_state;
pub mod preload_state;
pub mod server_snippets;
pub mod server_state;
mod settings_actions;
pub mod settings_state;
pub mod settings_types;
pub mod state;
mod state_dispatch;
mod stream_state;
mod studio_sampling;
pub mod studio_state;
pub mod theme;
pub mod title_summary;
mod transitions;
mod turn_actions;
mod turn_branching;
pub mod views;

#[cfg(test)]
mod export_security_tests;
#[cfg(test)]
mod hub_state_tests;
#[cfg(test)]
mod hub_sync_tests;
#[cfg(test)]
mod layout_state_tests;
#[cfg(test)]
mod mmproj_modality_tests;
#[cfg(test)]
mod p25_ergonomics_tests;
#[cfg(test)]
mod p26_features_tests;
#[cfg(test)]
mod p28_ergonomics_tests;
#[cfg(test)]
mod p29_branching_tests;
#[cfg(test)]
mod p30_discovery_tests;
#[cfg(test)]
mod p31_settings_tests;
#[cfg(test)]
mod security_ui_tests;
#[cfg(test)]
mod server_state_tests;
#[cfg(test)]
mod state_settings_tests;
#[cfg(test)]
mod state_tests;
#[cfg(test)]
mod studio_attachment_tests;
#[cfg(test)]
mod studio_state_tests;
#[cfg(test)]
mod theme_nav_tests;

use tracing_subscriber::EnvFilter;

use crate::state::AppState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    RunGui { open_gguf: Option<String> },
    PrintStdout(String),
    ErrorExit(String),
}

pub fn parse_cli_args<I, S>(args: I) -> CliAction
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut iter = args.into_iter();
    let _bin = iter.next();
    let Some(first) = iter.next() else {
        return CliAction::RunGui { open_gguf: None };
    };
    let arg = first.as_ref();
    match arg {
        "-h" | "--help" => match iter.next() {
            None => CliAction::PrintStdout(cli_help_text()),
            Some(extra) => unexpected_cli_arg(extra.as_ref()),
        },
        "-V" | "--version" => match iter.next() {
            None => CliAction::PrintStdout(format!("yali {}", env!("CARGO_PKG_VERSION"))),
            Some(extra) => unexpected_cli_arg(extra.as_ref()),
        },
        other if is_gguf_cli_path(other) => match iter.next() {
            None => CliAction::RunGui {
                open_gguf: Some(other.to_owned()),
            },
            Some(extra) => unexpected_cli_arg(extra.as_ref()),
        },
        other => unexpected_cli_arg(other),
    }
}

fn unexpected_cli_arg(arg: &str) -> CliAction {
    CliAction::ErrorExit(format!(
        "error: unrecognized argument '{arg}'\n\nUsage: yali [OPTIONS] [MODEL.gguf]\nTry 'yali --help' for more information."
    ))
}

fn is_gguf_cli_path(arg: &str) -> bool {
    let trimmed = arg.trim();
    !trimmed.is_empty()
        && !trimmed.starts_with('-')
        && std::path::Path::new(trimmed)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"))
}

fn cli_help_text() -> String {
    format!(
        "yali {} — Pure Rust native GPU-rendered Local AI Studio\n\n\
         Usage:\n\
           yali [OPTIONS] [MODEL.gguf]\n\n\
         Arguments:\n\
           [MODEL.gguf]     Optional local .gguf model to open in Library\n\n\
         Options:\n\
           -h, --help       Print help and exit\n\
           -V, --version    Print version and exit",
        env!("CARGO_PKG_VERSION")
    )
}

pub fn run(open_gguf: Option<String>) -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("yali=info,yali_backend=info,warn"));
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(filter)
        .with_target(false)
        .try_init();

    let boot = move || {
        let (mut state, task) = AppState::boot();
        if let Some(path) = open_gguf.clone() {
            state.set_pending_open_gguf(path);
        }
        (state, task)
    };
    iced::application(boot, AppState::update, views::view)
        .title(AppState::title)
        .theme(AppState::theme)
        .subscription(AppState::subscription)
        .window(window_settings())
        .antialiasing(true)
        .run()?;

    Ok(())
}

pub fn window_settings() -> iced::window::Settings {
    iced::window::Settings {
        size: iced::Size::new(1280.0, 820.0),
        min_size: Some(iced::Size::new(980.0, 620.0)),
        position: iced::window::Position::Centered,
        exit_on_close_request: false,
        icon: app_icon::window_icon(),
        #[cfg(target_os = "linux")]
        platform_specific: iced::window::settings::PlatformSpecific {
            application_id: String::from(app_icon::APP_ID),
            ..Default::default()
        },
        ..iced::window::Settings::default()
    }
}
