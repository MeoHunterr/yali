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

use iced::widget::{button, column, container, row, rule, stack, text};
use iced::{Alignment, Center, Element, Fill, Padding};

use crate::message::{ActiveView, Toast, ToastKind, UiMessage};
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

    let layered: Element<'_, UiMessage> = if let Some(toast) = state.toast_for_active_view() {
        stack![content_area, render_toast_overlay(toast)]
            .width(Fill)
            .height(Fill)
            .into()
    } else {
        content_area
    };

    container(
        row![nav_rail::view(state), rule::vertical(1), layered]
            .width(Fill)
            .height(Fill),
    )
    .width(Fill)
    .height(Fill)
    .style(theme::app_shell)
    .into()
}

fn render_toast_overlay(toast: &Toast) -> Element<'_, UiMessage> {
    let is_err = toast.kind == ToastKind::Error;
    let dot_color = if is_err {
        theme::DANGER
    } else {
        theme::SUCCESS
    };
    let card = container(
        row![
            text("●").size(10).color(dot_color),
            text(&toast.message).size(12).color(theme::TEXT_PRIMARY),
            button(text("×").size(13))
                .padding([1, 6])
                .style(theme::ghost_button)
                .on_press(UiMessage::DismissBanner),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
    )
    .max_width(440)
    .padding([8, 12])
    .style(theme::toast_box(is_err));

    container(card)
        .width(Fill)
        .height(Fill)
        .align_x(Alignment::End)
        .align_y(Alignment::Start)
        .padding(Padding {
            top: 52.0,
            right: 18.0,
            bottom: 0.0,
            left: 18.0,
        })
        .into()
}
