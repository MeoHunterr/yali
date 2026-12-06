use iced::widget::{button, container, row, text, tooltip};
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
            .spacing(theme::SPACE_SM)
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
            text(label)
                .size(12)
                .font(theme::SEMIBOLD)
                .wrapping(text::Wrapping::None)
        ]
        .spacing(5)
        .align_y(Center),
    )
    .padding([6, 10])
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

fn switcher_pill(state: &AppState) -> Element<'_, UiMessage> {
    if let Some(model) = state.active_model() {
        return active_switcher_pill(state, model);
    }
    idle_switcher_pill(state)
}

fn active_switcher_pill<'a>(
    state: &'a AppState,
    model: &'a yali_core::ModelDescriptor,
) -> Element<'a, UiMessage> {
    let active_pill = button(
        row![
            icon(Icon::Cpu, theme::ICON_SM, theme::p().accent),
            text(truncate(&model.display_name, 22))
                .size(12)
                .color(theme::p().text)
                .wrapping(text::Wrapping::None),
            container(text(model_badge(model)).size(10.5).font(Font::MONOSPACE))
                .padding([1, 6])
                .style(theme::neutral_pill),
            icon(Icon::ChevronDown, 12.0, theme::p().text_muted),
        ]
        .spacing(6)
        .align_y(Center),
    )
    .padding([5, 10])
    .width(Length::Shrink)
    .style(theme::switcher_pill(state.layout.model_switcher_open))
    .on_press(UiMessage::ToggleModelSwitcher);

    row![
        with_tooltip(
            active_pill,
            "Switch model  Ctrl+L",
            tooltip::Position::Bottom
        ),
        icon_button(
            Icon::Eject,
            "Eject model  Ctrl+Shift+E",
            Some(UiMessage::EjectModel),
        ),
    ]
    .spacing(4)
    .align_y(Center)
    .into()
}

fn idle_switcher_pill(state: &AppState) -> Element<'_, UiMessage> {
    let select_pill = button(
        row![
            icon(Icon::Cpu, theme::ICON_SM, theme::p().text_muted),
            text("Select a model (Ctrl+L)")
                .size(12.5)
                .color(theme::p().text_secondary),
            icon(Icon::ChevronDown, 12.0, theme::p().text_muted),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
    )
    .padding([5, 12])
    .width(Length::Shrink)
    .style(theme::switcher_pill(state.layout.model_switcher_open))
    .on_press(UiMessage::ToggleModelSwitcher);

    let mut group = row![with_tooltip(
        select_pill,
        "Select a model  Ctrl+L",
        tooltip::Position::Bottom
    )]
    .spacing(6)
    .align_y(Center);

    if let Some(last) = state.reloadable_model() {
        let reload_label = format!("Reload {}", truncate(&last.display_name, 14));
        let reload_pill = button(
            row![
                icon(Icon::Refresh, theme::ICON_SM, theme::p().accent),
                text(reload_label)
                    .size(12)
                    .color(theme::p().text)
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(6)
            .align_y(Center),
        )
        .padding([5, 11])
        .style(theme::chip_button(false))
        .on_press(UiMessage::ReloadLastModel);
        group = group.push(with_tooltip(
            reload_pill,
            "Reload last used model  Ctrl+R",
            tooltip::Position::Bottom,
        ));
    }
    group.into()
}
