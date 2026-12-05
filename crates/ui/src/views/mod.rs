pub mod chat;
pub mod engine_card;
pub mod hub;
pub mod library;
pub mod resources;
pub mod server;
pub mod settings;
pub mod top_bar;
pub mod widgets;

use iced::widget::{column, container, row};
use iced::{Alignment, Element, Fill, Length};

use crate::icons::Icon;
use crate::message::{ActiveView, Toast, ToastKind, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{dot, hairline_h, icon_button, wrapped};

pub const TOAST_MAX_WIDTH: f32 = 380.0;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    theme::set_mode(state.theme_mode);
    let main_pane: Element<'_, UiMessage> = match state.active_view {
        ActiveView::Chat => chat::view(state),
        ActiveView::ModelSearch => hub::view(state),
        ActiveView::Library => library::view(state),
        ActiveView::Server => server::view(state),
        ActiveView::Settings => settings::view(state),
    };

    let mut layered = column![container(main_pane).height(Fill)]
        .width(Fill)
        .height(Fill);
    if let Some(toast) = state.toast_for_active_view() {
        layered = layered.push(toast_lane(toast));
    }
    if state.hub.download_drawer_open {
        layered = layered.push(
            container(hub::downloads::drawer_view(state)).padding(theme::pad(
                0.0,
                theme::SPACE_XL,
                theme::SPACE_LG,
                theme::SPACE_XL,
            )),
        );
    }

    container(column![top_bar::view(state), hairline_h(), layered].height(Fill))
        .width(Fill)
        .height(Fill)
        .style(theme::canvas)
        .into()
}

fn toast_lane(toast: &Toast) -> Element<'_, UiMessage> {
    let is_err = toast.kind == ToastKind::Error;
    let tint = if is_err {
        theme::DANGER
    } else {
        theme::SUCCESS
    };
    let card = container(
        row![
            container(dot(tint)).padding(theme::pad(6.0, 0.0, 0.0, 0.0)),
            container(wrapped(&toast.message).size(12.5).color(theme::p().text)).width(Fill),
            icon_button(Icon::XClose, "Dismiss", Some(UiMessage::DismissBanner)),
        ]
        .spacing(theme::SPACE_MD)
        .align_y(Alignment::Start),
    )
    .width(Length::Fixed(TOAST_MAX_WIDTH))
    .padding(theme::pad(10.0, 8.0, 10.0, 14.0))
    .style(theme::toast_box(is_err));

    container(card)
        .width(Fill)
        .align_x(Alignment::End)
        .padding(theme::pad(
            0.0,
            theme::SPACE_XL,
            theme::SPACE_LG,
            theme::SPACE_XL,
        ))
        .into()
}
