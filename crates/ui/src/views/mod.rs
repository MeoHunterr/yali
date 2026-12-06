pub mod chat;
pub mod engine_card;
pub mod hub;
pub mod library;
pub mod resources;
pub mod server;
mod server_kit;
pub mod settings;
pub mod top_bar;
pub mod widgets;

use iced::widget::{column, container, opaque, row, stack};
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

    let mut base_col = column![top_bar::view(state), hairline_h()]
        .width(Fill)
        .height(Fill);
    if let Some(warning) = state.storage_warning.as_deref() {
        base_col = base_col.push(storage_warning_banner(warning));
    }
    base_col = base_col.push(container(main_pane).width(Fill).height(Fill));

    let base = container(base_col)
        .width(Fill)
        .height(Fill)
        .style(theme::canvas);

    let mut layers = stack![base].width(Fill).height(Fill);

    if state.layout.model_switcher_open && state.active_view == ActiveView::Chat {
        layers = layers
            .push(chat::switcher::backdrop())
            .push(chat::switcher::view(state));
    }

    if state.hub.download_drawer_open {
        layers = layers
            .push(hub::downloads::backdrop())
            .push(hub::downloads::popover_view(state));
    }

    if let Some(toast) = state.toast_for_active_view() {
        layers = layers.push(toast_overlay(toast));
    }

    layers.into()
}

fn storage_warning_banner(warning: &str) -> Element<'_, UiMessage> {
    container(
        row![
            dot(theme::DANGER),
            container(wrapped(warning).size(12).color(theme::p().text)).width(Fill),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Alignment::Center),
    )
    .width(Fill)
    .padding(theme::pad(6.0, theme::SPACE_XL, 6.0, theme::SPACE_XL))
    .style(theme::toast_box(true))
    .into()
}

fn toast_overlay(toast: &Toast) -> Element<'_, UiMessage> {
    let is_err = toast.kind == ToastKind::Error;
    let tint = if is_err {
        theme::DANGER
    } else {
        theme::SUCCESS
    };
    let card = opaque(
        container(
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
        .style(theme::toast_box(is_err)),
    );

    container(card)
        .width(Fill)
        .height(Fill)
        .align_x(Alignment::End)
        .align_y(Alignment::End)
        .padding(theme::pad(
            0.0,
            theme::SPACE_XL,
            theme::SPACE_LG,
            theme::SPACE_XL,
        ))
        .into()
}
