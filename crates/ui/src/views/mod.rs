pub mod chat;
mod chat_cards;
pub mod composer;
pub mod engine_card;
pub mod hub;
mod model_cards;
pub mod models;
pub mod nav_rail;
pub mod params_drawer;
pub mod server;
pub mod settings;
pub mod sidebar;

use iced::widget::{column, container, row, rule};
use iced::{Element, Fill};

use crate::message::{ActiveView, UiMessage};
use crate::state::AppState;
use crate::theme;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let main_pane: Element<'_, UiMessage> = match state.active_view {
        ActiveView::Chat => row![
            sidebar::view(state),
            column![chat::view(state), composer::view(state)]
                .width(Fill)
                .height(Fill),
        ]
        .width(Fill)
        .height(Fill)
        .into(),
        ActiveView::ModelSearch => hub::view(state),
        ActiveView::Library => models::view(state),
        ActiveView::Server => server::view(state),
        ActiveView::Settings => settings::view(state),
    };

    let content_area: Element<'_, UiMessage> = if state.hub.download_drawer_open {
        column![
            main_pane,
            rule::horizontal(1),
            hub::downloads::drawer_view(state),
        ]
        .width(Fill)
        .height(Fill)
        .into()
    } else {
        main_pane
    };

    container(
        row![nav_rail::view(state), rule::vertical(1), content_area]
            .width(Fill)
            .height(Fill),
    )
    .width(Fill)
    .height(Fill)
    .style(theme::app_shell)
    .into()
}
