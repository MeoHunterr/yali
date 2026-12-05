pub mod chat;
pub mod engine_card;
pub mod hub;
pub mod library;
pub mod server;
pub mod settings;
pub mod sidebar;
pub mod widgets;

use iced::widget::{column, container, row, stack, text};
use iced::{Alignment, Center, Element, Fill, Padding};

use crate::icons::Icon;
use crate::message::{ActiveView, Toast, ToastKind, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{HEADER_HEIGHT, dot, hairline_h, hairline_v, icon_button};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let main_pane: Element<'_, UiMessage> = match state.active_view {
        ActiveView::Chat => chat::view(state),
        ActiveView::ModelSearch => hub::view(state),
        ActiveView::Library => library::view(state),
        ActiveView::Server => server::view(state),
        ActiveView::Settings => settings::view(state),
    };

    let workspace: Element<'_, UiMessage> = if state.hub.download_drawer_open {
        column![main_pane, hairline_h(), hub::downloads::drawer_view(state)]
            .width(Fill)
            .height(Fill)
            .into()
    } else {
        main_pane
    };

    let canvas = container(workspace)
        .width(Fill)
        .height(Fill)
        .style(theme::canvas);

    let layered: Element<'_, UiMessage> = match state.toast_for_active_view() {
        Some(toast) => stack![canvas, render_toast_overlay(toast)]
            .width(Fill)
            .height(Fill)
            .into(),
        None => canvas.into(),
    };

    container(
        row![sidebar::view(state), hairline_v(), layered]
            .width(Fill)
            .height(Fill),
    )
    .width(Fill)
    .height(Fill)
    .style(theme::shell)
    .into()
}

fn render_toast_overlay(toast: &Toast) -> Element<'_, UiMessage> {
    let is_err = toast.kind == ToastKind::Error;
    let tint = if is_err {
        theme::DANGER
    } else {
        theme::SUCCESS
    };
    let card = container(
        row![
            dot(tint),
            text(&toast.message).size(12.5).color(theme::TEXT_PRIMARY),
            icon_button(Icon::XClose, "Dismiss", Some(UiMessage::DismissBanner)),
        ]
        .spacing(theme::SPACE_MD)
        .align_y(Center),
    )
    .max_width(460)
    .padding(Padding {
        top: 6.0,
        right: 6.0,
        bottom: 6.0,
        left: 14.0,
    })
    .style(theme::toast_box(is_err));

    container(card)
        .width(Fill)
        .height(Fill)
        .align_x(Alignment::End)
        .align_y(Alignment::Start)
        .padding(Padding {
            top: HEADER_HEIGHT + theme::SPACE_MD,
            right: theme::SPACE_XL,
            bottom: 0.0,
            left: theme::SPACE_XL,
        })
        .into()
}
