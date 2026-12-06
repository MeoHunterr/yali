pub mod brand_icons;
pub mod coordinator;
mod coordinator_bootstrap;
mod coordinator_hub;
mod coordinator_lifecycle;
mod coordinator_models;
mod coordinator_ops;
mod coordinator_picker;
pub mod coordinator_server;
mod coordinator_studio;
mod coordinator_turns;
mod events_state;
pub mod hub_state;
pub mod icons;
pub mod layout_state;
pub mod message;
mod message_types;
mod model_state;
pub mod server_state;
pub mod state;
mod stream_state;
pub mod studio_state;
pub mod theme;
mod transitions;
mod turn_actions;
pub mod views;

#[cfg(test)]
mod hub_state_tests;
#[cfg(test)]
mod layout_state_tests;
#[cfg(test)]
mod server_state_tests;
#[cfg(test)]
mod state_tests;
#[cfg(test)]
mod studio_state_tests;
#[cfg(test)]
mod theme_nav_tests;

use tracing_subscriber::EnvFilter;

use crate::state::AppState;

pub fn run() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("yali=info,yali_backend=info,warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();

    iced::application(AppState::boot, AppState::update, views::view)
        .title(AppState::title)
        .theme(AppState::theme)
        .subscription(AppState::subscription)
        .exit_on_close_request(false)
        .window_size((1280.0, 820.0))
        .centered()
        .antialiasing(true)
        .run()?;

    Ok(())
}
