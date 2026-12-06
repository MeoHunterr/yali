use iced::widget::{Space, button, container, row, text, tooltip};
use iced::{Alignment, Center, Element, Fill, Length};
use yali_core::ThemeMode;

use crate::icons::{Icon, brand_mark, icon};
use crate::layout_state::NAV_TABS;
use crate::message::{ActiveView, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{TOP_BAR_HEIGHT, single_line, with_tooltip};

pub fn tab_meta(view: ActiveView) -> (Icon, &'static str) {
    match view {
        ActiveView::Chat => (Icon::Chat, "Chat"),
        ActiveView::ModelSearch => (Icon::Search, "Model Search"),
        ActiveView::Library => (Icon::Library, "Library"),
        ActiveView::Server => (Icon::Server, "Model Server"),
        ActiveView::Settings => (Icon::Settings, "Settings"),
    }
}

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let brand = row![
        brand_mark(24.0),
        text("yali")
            .size(19)
            .font(theme::BOLD)
            .color(theme::p().text),
    ]
    .spacing(10)
    .align_y(Center);

    let bar = row![
        container(brand).width(Fill).align_x(Alignment::Start),
        nav_track(state.active_view),
        container(trailing(state))
            .width(Fill)
            .align_x(Alignment::End),
    ]
    .spacing(theme::SPACE_MD)
    .align_y(Center);

    container(bar)
        .width(Fill)
        .height(TOP_BAR_HEIGHT)
        .padding([0.0, theme::SPACE_LG])
        .center_y(TOP_BAR_HEIGHT)
        .style(theme::top_bar)
        .into()
}

fn nav_track<'a>(active: ActiveView) -> Element<'a, UiMessage> {
    let pills = NAV_TABS
        .iter()
        .map(|target| nav_pill(*target, *target == active));
    container(row(pills).spacing(2).align_y(Center))
        .padding(3)
        .width(Length::Shrink)
        .style(theme::nav_track)
        .into()
}

fn nav_pill<'a>(target: ActiveView, is_active: bool) -> Element<'a, UiMessage> {
    let (kind, label) = tab_meta(target);
    let pal = theme::p();
    let (tint, font) = if is_active {
        (pal.text, theme::BOLD)
    } else {
        (pal.text_secondary, theme::SEMIBOLD)
    };
    let mut content = row![].spacing(7).align_y(Center);
    if is_active {
        content = content
            .push(container(Space::new().width(7).height(7)).style(theme::status_dot(pal.accent)));
    }
    content = content
        .push(icon(kind, theme::ICON_SM, tint))
        .push(single_line(label).size(13).font(font).color(tint));
    button(content)
        .padding([6, 11])
        .style(theme::nav_pill(is_active))
        .on_press(UiMessage::SwitchView(target))
        .into()
}

fn trailing(state: &AppState) -> Element<'_, UiMessage> {
    let theme_tip = match state.theme_mode {
        ThemeMode::Dark => "Switch to light mode",
        ThemeMode::Light => "Switch to dark mode",
    };
    let theme_icon = match state.theme_mode {
        ThemeMode::Dark => Icon::Sun,
        ThemeMode::Light => Icon::Moon,
    };
    row![
        downloads_button(state),
        square_button(theme_icon, theme_tip, false, UiMessage::ToggleTheme),
        square_button(
            Icon::Settings,
            "Settings",
            state.active_view == ActiveView::Settings,
            UiMessage::SwitchView(ActiveView::Settings),
        ),
    ]
    .spacing(6)
    .align_y(Center)
    .into()
}

fn square_button<'a>(
    kind: Icon,
    tip: &'a str,
    is_active: bool,
    on_press: UiMessage,
) -> Element<'a, UiMessage> {
    let tint = if is_active {
        theme::p().accent_hover
    } else {
        theme::p().text_secondary
    };
    let btn = button(container(icon(kind, theme::ICON_MD, tint)).center(34))
        .padding(0)
        .style(theme::row_button(is_active))
        .on_press(on_press);
    with_tooltip(btn, tip, tooltip::Position::Bottom)
}

fn downloads_button(state: &AppState) -> Element<'_, UiMessage> {
    let open = state.hub.download_drawer_open;
    let tint = if open {
        theme::p().accent_hover
    } else {
        theme::p().text_secondary
    };
    let mut label = row![
        icon(Icon::Download, theme::ICON_SM, tint),
        single_line("Downloads").size(12.5).font(theme::SEMIBOLD),
    ]
    .spacing(7)
    .align_y(Center);
    let count = state.hub.active_download_count();
    if count > 0 {
        label = label.push(
            container(text(count.to_string()).size(10.5).font(theme::BOLD))
                .padding([1, 7])
                .style(theme::accent_badge),
        );
    }
    button(label)
        .padding([7, 12])
        .style(theme::row_button(open))
        .on_press(UiMessage::ToggleDownloadDrawer)
        .into()
}
