mod chats;
mod context;
mod filters;
mod telemetry;

use iced::widget::{Space, button, column, container, row, space, text, tooltip};
use iced::{Center, Element, Fill};

use crate::icons::{Icon, icon};
use crate::layout_state::SidebarContext;
use crate::message::{ActiveView, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{hairline_h, icon_button, with_tooltip};

pub const EXPANDED_WIDTH: f32 = 248.0;
pub const COLLAPSED_WIDTH: f32 = 52.0;

const NAV_ITEMS: [(Icon, &str, ActiveView); 4] = [
    (Icon::Chat, "Chat", ActiveView::Chat),
    (Icon::Search, "Model Search", ActiveView::ModelSearch),
    (Icon::Library, "Library", ActiveView::Library),
    (Icon::Server, "Model Server", ActiveView::Server),
];

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    if state.layout.sidebar_collapsed {
        collapsed_rail(state)
    } else {
        expanded(state)
    }
}

fn expanded(state: &AppState) -> Element<'_, UiMessage> {
    let nav = NAV_ITEMS.iter().map(|(kind, label, target)| {
        nav_row(*kind, label, *target == state.active_view, None)
            .on_press(UiMessage::SwitchView(*target))
            .into()
    });
    let middle: Element<'_, UiMessage> = match state.sidebar_context() {
        SidebarContext::Chats => chats::view(state),
        SidebarContext::SearchFilters => filters::view(state),
        SidebarContext::LibraryTabs => context::library_tabs(state),
        SidebarContext::ServerStatus => context::server_status(state),
        SidebarContext::SettingsInfo => context::settings_info(state),
    };

    container(
        column![
            column![brand_row(), column(nav).spacing(2)]
                .spacing(theme::SPACE_MD)
                .padding([theme::SPACE_MD, theme::SPACE_SM]),
            hairline_h(),
            container(middle)
                .height(Fill)
                .padding([theme::SPACE_MD, theme::SPACE_SM]),
            hairline_h(),
            bottom_dock(state),
        ]
        .height(Fill),
    )
    .width(EXPANDED_WIDTH)
    .height(Fill)
    .style(theme::shell)
    .into()
}

fn brand_row<'a>() -> Element<'a, UiMessage> {
    let mark = container(Space::new().width(10).height(10)).style(theme::status_dot(theme::ACCENT));
    row![
        mark,
        text("yali")
            .size(16)
            .font(theme::SEMIBOLD)
            .color(theme::TEXT_PRIMARY),
        space::horizontal(),
        icon_button(
            Icon::SidebarToggle,
            "Collapse sidebar  Ctrl+B",
            Some(UiMessage::ToggleSidebar)
        ),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center)
    .padding([0.0, theme::SPACE_XS])
    .into()
}

pub(crate) fn nav_row<'a>(
    kind: Icon,
    label: &'a str,
    is_active: bool,
    trailing: Option<Element<'a, UiMessage>>,
) -> button::Button<'a, UiMessage> {
    let tint = if is_active {
        theme::ACCENT_HOVER
    } else {
        theme::TEXT_SECONDARY
    };
    let mut content = row![icon(kind, theme::ICON_MD, tint), text(label).size(13)]
        .spacing(10)
        .align_y(Center);
    if let Some(extra) = trailing {
        content = content.push(space::horizontal()).push(extra);
    }
    button(content)
        .width(Fill)
        .padding([7, 10])
        .style(theme::row_button(is_active))
}

fn bottom_dock(state: &AppState) -> Element<'_, UiMessage> {
    let mut dock = column![].spacing(2);
    if !state.hub.downloads.is_empty() {
        let active = state.hub.active_download_count();
        let badge = text(if active > 0 {
            format!("{active} active")
        } else {
            state.hub.downloads.len().to_string()
        })
        .size(11)
        .color(if active > 0 {
            theme::ACCENT_HOVER
        } else {
            theme::TEXT_MUTED
        });
        dock = dock.push(
            nav_row(
                Icon::Download,
                "Downloads",
                state.hub.download_drawer_open,
                Some(badge.into()),
            )
            .on_press(UiMessage::ToggleDownloadDrawer),
        );
    }
    dock.push(telemetry::view(state))
        .push(
            nav_row(
                Icon::Settings,
                "Settings",
                state.active_view == ActiveView::Settings,
                None,
            )
            .on_press(UiMessage::SwitchView(ActiveView::Settings)),
        )
        .padding([theme::SPACE_SM, theme::SPACE_SM])
        .into()
}

fn rail_button<'a>(
    kind: Icon,
    tip: &'a str,
    is_active: bool,
    on_press: UiMessage,
) -> Element<'a, UiMessage> {
    let tint = if is_active {
        theme::ACCENT_HOVER
    } else {
        theme::TEXT_SECONDARY
    };
    let btn = button(container(icon(kind, theme::ICON_MD, tint)).center(36))
        .padding(0)
        .style(theme::row_button(is_active))
        .on_press(on_press);
    with_tooltip(btn, tip, tooltip::Position::Right)
}

fn collapsed_rail(state: &AppState) -> Element<'_, UiMessage> {
    let nav = NAV_ITEMS.iter().map(|(kind, label, target)| {
        rail_button(
            *kind,
            label,
            *target == state.active_view,
            UiMessage::SwitchView(*target),
        )
    });
    let mut bottom = column![].spacing(4).align_x(Center);
    if !state.hub.downloads.is_empty() {
        bottom = bottom.push(rail_button(
            Icon::Download,
            "Downloads",
            state.hub.download_drawer_open,
            UiMessage::ToggleDownloadDrawer,
        ));
    }
    bottom = bottom
        .push(telemetry::rail_indicator(state))
        .push(rail_button(
            Icon::Settings,
            "Settings",
            state.active_view == ActiveView::Settings,
            UiMessage::SwitchView(ActiveView::Settings),
        ));

    container(
        column![
            rail_button(
                Icon::SidebarToggle,
                "Expand sidebar  Ctrl+B",
                false,
                UiMessage::ToggleSidebar
            ),
            hairline_h(),
            column(nav).spacing(4).align_x(Center),
            space::vertical(),
            bottom,
        ]
        .spacing(theme::SPACE_SM)
        .align_x(Center)
        .padding([theme::SPACE_MD, 0.0])
        .height(Fill),
    )
    .width(COLLAPSED_WIDTH)
    .height(Fill)
    .style(theme::shell)
    .into()
}
