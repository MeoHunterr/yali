use iced::widget::{column, container, row, text};
use iced::{Center, Element, Fill, Font};

use crate::icons::Icon;
use crate::message::{ActiveView, LibraryTab, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::sidebar::nav_row;
use crate::views::widgets::{Tone, dot, icon_label_button, section_label, truncate};

fn count_badge<'a>(count: usize, highlight: bool) -> Element<'a, UiMessage> {
    text(count.to_string())
        .size(11)
        .color(if highlight {
            theme::ACCENT_HOVER
        } else {
            theme::TEXT_MUTED
        })
        .into()
}

pub fn library_tabs(state: &AppState) -> Element<'_, UiMessage> {
    let tab = state.hub.library_tab;
    let active_downloads = state.hub.active_download_count();
    column![
        container(section_label("LIBRARY")).padding([0.0, theme::SPACE_XS]),
        column![
            nav_row(
                Icon::Folder,
                "Installed",
                tab == LibraryTab::Installed,
                Some(count_badge(state.models.len(), false)),
            )
            .on_press(UiMessage::SelectLibraryTab(LibraryTab::Installed)),
            nav_row(
                Icon::Download,
                "Downloads",
                tab == LibraryTab::Downloads,
                Some(count_badge(state.hub.downloads.len(), active_downloads > 0)),
            )
            .on_press(UiMessage::SelectLibraryTab(LibraryTab::Downloads)),
        ]
        .spacing(2),
        icon_label_button(
            Icon::Search,
            "Find models",
            Tone::Ghost,
            Some(UiMessage::SwitchView(ActiveView::ModelSearch)),
        ),
    ]
    .spacing(theme::SPACE_SM)
    .into()
}

pub fn server_status(state: &AppState) -> Element<'_, UiMessage> {
    let running = state.server.status.running;
    let (label, tint) = if running {
        ("Running", theme::SUCCESS)
    } else {
        ("Stopped", theme::TEXT_MUTED)
    };
    let toggle = if running {
        icon_label_button(
            Icon::StopSquare,
            "Stop server",
            Tone::Danger,
            Some(UiMessage::ToggleApiServer),
        )
    } else {
        icon_label_button(
            Icon::Play,
            "Start server",
            Tone::Primary,
            Some(UiMessage::ToggleApiServer),
        )
    };
    column![
        section_label("SERVER"),
        row![dot(tint), text(label).size(13).color(theme::TEXT_PRIMARY)]
            .spacing(theme::SPACE_SM)
            .align_y(Center),
        text(state.server.endpoint_url())
            .size(11)
            .font(Font::MONOSPACE)
            .color(theme::TEXT_SECONDARY),
        text!("{} requests logged", state.server.logs.len())
            .size(11.5)
            .color(theme::TEXT_MUTED),
        toggle,
    ]
    .spacing(theme::SPACE_SM)
    .padding([0.0, theme::SPACE_XS])
    .into()
}

fn status_line<'a>(label: &'a str, value: String, tint: iced::Color) -> Element<'a, UiMessage> {
    column![
        text(label).size(11).color(theme::TEXT_MUTED),
        row![dot(tint), text(value).size(12).color(theme::TEXT_SECONDARY)]
            .spacing(theme::SPACE_SM)
            .align_y(Center),
    ]
    .spacing(4)
    .width(Fill)
    .into()
}

pub fn settings_info(state: &AppState) -> Element<'_, UiMessage> {
    let (engine, engine_tint) = if state.server.engine_configured {
        ("llama-server ready", theme::SUCCESS)
    } else {
        ("llama-server missing", theme::WARNING)
    };
    let (token, token_tint) = if state.hub.hf_token_configured {
        ("Token configured", theme::SUCCESS)
    } else {
        ("Anonymous access", theme::TEXT_MUTED)
    };
    column![
        section_label("STATUS"),
        status_line("Inference engine", engine.to_owned(), engine_tint),
        status_line("Hugging Face", token.to_owned(), token_tint),
        status_line(
            "Models directory",
            truncate(&state.settings.default_models_dir, 30),
            theme::TEXT_MUTED,
        ),
    ]
    .spacing(theme::SPACE_MD)
    .padding([0.0, theme::SPACE_XS])
    .into()
}
