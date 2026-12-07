use iced::widget::{button, container, progress_bar, row, text, tooltip};
use iced::{Center, Color, Element, Font, Length};

use crate::icons::{Icon, icon};
use crate::layout_state::LoadingModelState;
use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::resources::{device_title, meters};
use crate::views::widgets::{dot, single_line, truncate, with_tooltip};

pub(super) fn loading_status_pill(loading: &LoadingModelState) -> Element<'_, UiMessage> {
    let dots = match loading.pulse_phase % 3 {
        0 => ".",
        1 => "..",
        _ => "...",
    };
    let dot_tint = if loading.pulse_phase.is_multiple_of(2) {
        theme::WARNING
    } else {
        Color {
            a: 0.45,
            ..theme::WARNING
        }
    };
    let label = format!("Loading {}{dots}", truncate(&loading.display_name, 16));
    container(
        row![
            dot(dot_tint),
            icon(Icon::Cpu, 12.0, theme::WARNING),
            single_line(label)
                .size(11.5)
                .font(theme::SEMIBOLD)
                .color(theme::WARNING),
        ]
        .spacing(6)
        .align_y(Center),
    )
    .padding([4, 10])
    .style(theme::pill(theme::WARNING))
    .into()
}

pub(super) fn telemetry_pill(state: &AppState) -> Option<Element<'_, UiMessage>> {
    let hw = state.hardware.as_ref()?;
    let list = meters(hw);
    let primary = list.first()?;
    let ratio = primary.ratio();
    let tint = if ratio >= 0.90 {
        theme::DANGER
    } else if ratio >= 0.75 {
        theme::WARNING
    } else {
        theme::SUCCESS
    };
    let label = format!("{} {}", primary.label, primary.summary());
    let tip = match list.get(1) {
        Some(ram) => format!(
            "{} · {} {} · Click to refresh",
            device_title(hw),
            ram.label,
            ram.summary()
        ),
        None => format!("{} · Click to refresh", device_title(hw)),
    };
    let pill = button(
        row![
            text(label)
                .size(10.5)
                .font(Font::MONOSPACE)
                .color(theme::p().text_secondary)
                .wrapping(text::Wrapping::None),
            progress_bar(0.0..=1.0, ratio)
                .length(Length::Fixed(32.0))
                .girth(4)
                .style(theme::studio_progress_bar(tint)),
        ]
        .spacing(6)
        .align_y(Center),
    )
    .padding([4, 8])
    .style(theme::chip_button(false))
    .on_press(UiMessage::ProbeHardware);

    Some(with_tooltip(pill, tip, tooltip::Position::Bottom))
}
