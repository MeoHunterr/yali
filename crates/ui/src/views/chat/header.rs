use iced::widget::{Row, button, container, row, text, tooltip};
use iced::{Alignment, Center, Element, Fill, Font, Length};
use yali_core::ExportFormat;

use crate::icons::{Icon, icon};
use crate::layout_state::model_badge;
use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{Tone, icon_button, icon_label_button, truncate, with_tooltip};

pub const TOOLBAR_HEIGHT: f32 = 44.0;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let left = container(
        row![
            toggle_button(
                Icon::SidebarToggle,
                "Conversations",
                "Toggle conversations  Ctrl+B",
                state.layout.conversations_open,
                UiMessage::ToggleConversations,
            ),
            with_tooltip(
                icon_label_button(Icon::Plus, "New", Tone::Subtle, Some(UiMessage::NewChat)),
                "New chat  Ctrl+N",
                tooltip::Position::Bottom,
            ),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
    )
    .width(Fill)
    .align_x(Alignment::Start);

    let right = container(trailing_actions(state))
        .width(Fill)
        .align_x(Alignment::End);

    container(
        row![left, switcher_pill(state), right]
            .spacing(theme::SPACE_MD)
            .align_y(Center),
    )
    .width(Fill)
    .height(TOOLBAR_HEIGHT)
    .center_y(TOOLBAR_HEIGHT)
    .into()
}

fn toggle_button<'a>(
    kind: Icon,
    label: &'a str,
    tip: &'a str,
    is_open: bool,
    on_press: UiMessage,
) -> Element<'a, UiMessage> {
    let tint = if is_open {
        theme::p().accent_hover
    } else {
        theme::p().text_secondary
    };
    let btn = button(
        row![
            icon(kind, theme::ICON_SM, tint),
            text(label).size(12.5).font(theme::SEMIBOLD)
        ]
        .spacing(6)
        .align_y(Center),
    )
    .padding([7, 12])
    .style(theme::chip_button(is_open))
    .on_press(on_press);
    with_tooltip(btn, tip, tooltip::Position::Bottom)
}

fn trailing_actions(state: &AppState) -> Element<'_, UiMessage> {
    let has_conv = state.active_conversation().is_some();
    let last_message = state.active_entries.last().map(|e| e.message.id.clone());
    let can_fork = !state.is_streaming() && last_message.is_some();

    let mut actions = row![].spacing(4).align_y(Center);
    if let Some(stream) = &state.active_stream {
        actions = actions.push(
            container(
                text!("{:.1} tok/s", stream.live_tps)
                    .size(11)
                    .font(Font::MONOSPACE),
            )
            .padding([3, 10])
            .style(theme::pill(theme::p().accent)),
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
        .push(toggle_button(
            Icon::Sliders,
            "Parameters",
            "Toggle parameters  Ctrl+I",
            state.layout.inspector_open,
            UiMessage::ToggleInspector,
        ))
        .into()
}

type PillParts<'a> = (Row<'a, UiMessage>, UiMessage, &'static str);

fn pill_parts(state: &AppState) -> PillParts<'_> {
    let chevron = icon(Icon::ChevronDown, 12.0, theme::p().text_muted);
    if let Some(model) = state.active_model() {
        let content = row![
            icon(Icon::Cpu, theme::ICON_SM, theme::p().accent),
            text(truncate(&model.display_name, 34))
                .size(12.5)
                .color(theme::p().text)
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
            icon(Icon::Refresh, theme::ICON_SM, theme::p().accent),
            text("Reload last model").size(12.5).color(theme::p().text),
            text(truncate(&model.display_name, 22))
                .size(12)
                .color(theme::p().text_muted)
                .wrapping(text::Wrapping::None),
        ];
        (
            content,
            UiMessage::ReloadLastModel,
            "Reload the ejected model",
        )
    } else {
        let content = row![
            icon(Icon::Cpu, theme::ICON_SM, theme::p().text_muted),
            text("Select a model")
                .size(12.5)
                .color(theme::p().text_secondary),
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
