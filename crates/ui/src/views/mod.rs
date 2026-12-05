pub mod chat;
pub mod composer;
mod model_cards;
pub mod models;
pub mod sidebar;

use iced::widget::{column, container, row};
use iced::{Element, Fill};

use crate::message::{ActiveView, UiMessage};
use crate::state::AppState;
use crate::theme;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let main_pane: Element<'_, UiMessage> = match state.active_view {
        ActiveView::Chat => column![chat::view(state), composer::view(state)]
            .width(Fill)
            .height(Fill)
            .into(),
        ActiveView::Models => models::view(state),
    };

    container(
        row![sidebar::view(state), main_pane]
            .width(Fill)
            .height(Fill),
    )
    .width(Fill)
    .height(Fill)
    .style(theme::app_shell)
    .into()
}
