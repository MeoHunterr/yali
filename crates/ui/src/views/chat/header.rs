use iced::widget::{Row, button, container, row, text, tooltip};
use iced::{Alignment, Center, Element, Fill, Font, Length};
use yali_core::ExportFormat;

use crate::icons::{Icon, icon};
use crate::layout_state::model_badge;
use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{HEADER_HEIGHT, hairline_h, icon_button, truncate, with_tooltip};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let title = state
        .active_conversation()
        .map(|c| c.title.trim())
        .filter(|t| !t.is_empty())
        .unwrap_or("New Chat");

    let left = container(
        text(truncate(title, 40))
            .size(13.5)
            .font(theme::SEMIBOLD)
            .color(theme::TEXT_PRIMARY)
            .wrapping(text::Wrapping::None),
    )
    .width(Fill)
    .align_x(Alignment::Start);

    let right = container(trailing_actions(state))
        .width(Fill)
        .align_x(Alignment::End);

    iced::widget::column![
        container(
            row![left, switcher_pill(state), right]
                .spacing(theme::SPACE_MD)
                .align_y(Center),
        )
        .width(Fill)
        .height(HEADER_HEIGHT)
        .padding([0.0, theme::SPACE_LG])
        .center_y(HEADER_HEIGHT),
        hairline_h(),
    ]
    .into()
}

fn trailing_actions(state: &AppState) -> Element<'_, UiMessage> {
    let has_conv = state.active_conversation().is_some();
    let last_message = state.active_entries.last().map(|e| e.message.id.clone());
    let can_fork = !state.is_streaming() && last_message.is_some();

    let mut actions = row![].spacing(2).align_y(Center);
    if let Some(stream) = &state.active_stream {
        actions = actions.push(
            container(
                text!("{:.1} tok/s", stream.live_tps)
                    .size(11)
                    .font(Font::MONOSPACE),
            )
            .padding([3, 8])
            .style(theme::pill(theme::ACCENT)),
        );
    }
    actions
        .push(icon_button(
            Icon::Download,
            "Export as Markdown",
            has_conv.then_some(UiMessage::ExportConversation(ExportFormat::Markdown)),
        ))
        .push(icon_button(
            Icon::Code,
            "Export as JSON",
            has_conv.then_some(UiMessage::ExportConversation(ExportFormat::Json)),
        ))
        .push(icon_button(
            Icon::Fork,
            "Fork conversation",
            last_message
                .filter(|_| can_fork)
                .map(UiMessage::ForkConversationHere),
        ))
        .push(inspector_toggle(state.layout.inspector_open))
        .into()
}

fn inspector_toggle<'a>(is_open: bool) -> Element<'a, UiMessage> {
    let tint = if is_open {
        theme::ACCENT_HOVER
    } else {
        theme::TEXT_SECONDARY
    };
    let btn = button(container(icon(Icon::ExternalSplit, theme::ICON_MD, tint)).center(28))
        .padding(0)
        .style(theme::row_button(is_open))
        .on_press(UiMessage::ToggleInspector);
    with_tooltip(btn, "Toggle inspector", tooltip::Position::Bottom)
}

type PillParts<'a> = (Row<'a, UiMessage>, UiMessage, &'static str);

fn pill_parts(state: &AppState) -> PillParts<'_> {
    let chevron = icon(Icon::ChevronDown, 12.0, theme::TEXT_MUTED);
    if let Some(model) = state.active_model() {
        let content = row![
            icon(Icon::Cpu, theme::ICON_SM, theme::ACCENT),
            text(truncate(&model.display_name, 34))
                .size(12.5)
                .color(theme::TEXT_PRIMARY)
                .wrapping(text::Wrapping::None),
            container(text(model_badge(model)).size(10.5).font(Font::MONOSPACE))
                .padding([1, 6])
                .style(theme::neutral_pill),
            chevron,
        ];
        (
            content,
            UiMessage::ToggleModelSwitcher,
            "Switch model  Ctrl+L",
        )
    } else if let Some(model) = state.reloadable_model() {
        let content = row![
            icon(Icon::Refresh, theme::ICON_SM, theme::ACCENT),
            text("Reload last model")
                .size(12.5)
                .color(theme::TEXT_PRIMARY),
            text(truncate(&model.display_name, 22))
                .size(12)
                .color(theme::TEXT_MUTED)
                .wrapping(text::Wrapping::None),
        ];
        (
            content,
            UiMessage::ReloadLastModel,
            "Reload the ejected model",
        )
    } else {
        let content = row![
            icon(Icon::Cpu, theme::ICON_SM, theme::TEXT_MUTED),
            text("Select a model")
                .size(12.5)
                .color(theme::TEXT_SECONDARY),
            chevron,
        ];
        (
            content,
            UiMessage::ToggleModelSwitcher,
            "Select a model  Ctrl+L",
        )
    }
}

fn switcher_pill(state: &AppState) -> Element<'_, UiMessage> {
    let (content, on_press, tip) = pill_parts(state);
    let pill = button(content.spacing(theme::SPACE_SM).align_y(Center))
        .padding([5, 12])
        .width(Length::Shrink)
        .style(theme::switcher_pill(state.layout.model_switcher_open))
        .on_press(on_press);

    let mut group = row![with_tooltip(pill, tip, tooltip::Position::Bottom)]
        .spacing(4)
        .align_y(Center);
    if state.reloadable_model().is_some() {
        group = group.push(icon_button(
            Icon::ChevronDown,
            "Choose another model",
            Some(UiMessage::ToggleModelSwitcher),
        ));
    }
    group.into()
}
