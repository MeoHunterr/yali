use iced::font::{self, Font};
use iced::widget::{button, column, container, rule, space, text};
use iced::{Center, Element, Fill};

use crate::message::{ActiveView, UiMessage};
use crate::state::AppState;
use crate::theme;

const NAV_RAIL_WIDTH: f32 = 82.0;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let bold_font = Font {
        weight: font::Weight::Bold,
        ..Font::default()
    };

    let brand = container(text("YALI").size(14).font(bold_font).color(theme::ACCENT))
        .width(Fill)
        .align_x(Center)
        .padding([6, 0]);

    let nav_buttons = column![
        nav_item("💬", "Chat", ActiveView::Chat, state.active_view),
        nav_item("⌕", "Search", ActiveView::ModelSearch, state.active_view),
        nav_item("◫", "Library", ActiveView::Library, state.active_view),
        nav_item("⇄", "Server", ActiveView::Server, state.active_view),
        nav_item("⚙", "Settings", ActiveView::Settings, state.active_view),
    ]
    .spacing(theme::SPACE_SM)
    .width(Fill);

    let downloads_btn = render_downloads_badge(state);

    container(
        column![
            brand,
            rule::horizontal(1),
            nav_buttons,
            space::vertical(),
            rule::horizontal(1),
            downloads_btn,
        ]
        .spacing(theme::SPACE_SM)
        .padding([theme::SPACE_MD, theme::SPACE_SM])
        .height(Fill)
        .width(Fill),
    )
    .width(NAV_RAIL_WIDTH)
    .height(Fill)
    .style(theme::sidebar_shell)
    .into()
}

fn nav_item(
    icon: &'static str,
    label: &'static str,
    target: ActiveView,
    active: ActiveView,
) -> Element<'static, UiMessage> {
    let is_selected = target == active;
    let body = column![text(icon).size(18), text(label).size(11),]
        .spacing(2)
        .align_x(Center)
        .width(Fill);

    button(body)
        .width(Fill)
        .padding([8, 4])
        .style(theme::conversation_row_button(is_selected))
        .on_press(UiMessage::SwitchView(target))
        .into()
}

fn render_downloads_badge(state: &AppState) -> Element<'_, UiMessage> {
    let active_count = state.hub.active_download_count();
    let total_count = state.hub.downloads.len();
    let label = if active_count > 0 {
        format!("{active_count} active")
    } else if total_count > 0 {
        format!("{total_count} jobs")
    } else {
        "Queue".to_owned()
    };
    let tint = if active_count > 0 {
        theme::ACCENT
    } else {
        theme::TEXT_SECONDARY
    };

    let body = column![
        text("↓").size(16).color(tint),
        text(label).size(10.5).color(tint),
    ]
    .spacing(2)
    .align_x(Center)
    .width(Fill);

    button(body)
        .width(Fill)
        .padding([7, 4])
        .style(theme::conversation_row_button(
            state.hub.download_drawer_open,
        ))
        .on_press(UiMessage::ToggleDownloadDrawer)
        .into()
}
