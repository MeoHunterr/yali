use iced::widget::{button, container, row, space, text, tooltip};
use iced::{Center, Element, Fill, Font, Length};
use yali_core::ExportFormat;

use crate::icons::{Icon, icon};
use crate::layout_state::model_badge;
use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::chat::header_pills::{loading_status_pill, telemetry_pill};
use crate::views::widgets::{Tone, icon_button, icon_label_button, truncate, with_tooltip};

pub const TOOLBAR_HEIGHT: f32 = 44.0;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let both_open = state.layout.conversations_open && state.layout.inspector_open;
    let conv_label = if both_open { "Chats" } else { "Conversations" };
    let left = row![
        toggle_button(
            Icon::SidebarToggle,
            conv_label,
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
    .spacing(theme::SPACE_XS)
    .align_y(Center);

    let center = center_control(state, both_open);
    let right = trailing_actions(state, both_open);

    container(
        row![
            left,
            space::horizontal(),
            center,
            space::horizontal(),
            right
        ]
        .spacing(theme::SPACE_XS)
        .align_y(Center)
        .width(Fill),
    )
    .width(Fill)
    .height(TOOLBAR_HEIGHT)
    .center_y(TOOLBAR_HEIGHT)
    .into()
}

fn center_control(state: &AppState, compact: bool) -> Element<'_, UiMessage> {
    if let Some(loading) = &state.layout.loading_model {
        return row![
            loading_status_pill(loading),
            icon_button(
                Icon::Eject,
                "Cancel & eject  Ctrl+Shift+E",
                Some(UiMessage::EjectModel),
            ),
        ]
        .spacing(4)
        .align_y(Center)
        .into();
    }
    switcher_pill(state, compact)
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
    .padding([5, 9])
    .style(theme::chip_button(is_open))
    .on_press(on_press);
    with_tooltip(btn, tip, tooltip::Position::Bottom)
}

fn trailing_actions(state: &AppState, compact: bool) -> Element<'_, UiMessage> {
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
            .padding([3, 8])
            .style(theme::pill(theme::p().accent)),
        );
    }
    if let Some(vram_pill) = telemetry_pill(state) {
        actions = actions.push(vram_pill);
    }
    let params_label = if compact { "Params" } else { "Parameters" };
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
            params_label,
            "Toggle parameters  Ctrl+I",
            state.layout.inspector_open,
            UiMessage::ToggleInspector,
        ))
        .into()
}

fn switcher_pill(state: &AppState, compact: bool) -> Element<'_, UiMessage> {
    if let Some(model) = state.active_model() {
        return active_switcher_pill(state, model, compact);
    }
    idle_switcher_pill(state, compact)
}

fn active_switcher_pill<'a>(
    state: &'a AppState,
    model: &'a yali_core::ModelDescriptor,
    compact: bool,
) -> Element<'a, UiMessage> {
    let max_chars = if compact { 16 } else { 22 };
    let active_pill = button(
        row![
            icon(Icon::Cpu, theme::ICON_SM, theme::p().accent),
            text(truncate(&model.display_name, max_chars))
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
    .padding([5, 9])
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

fn idle_switcher_pill(state: &AppState, compact: bool) -> Element<'_, UiMessage> {
    let prompt_label = if compact {
        "Select model (Ctrl+L)"
    } else {
        "Select a model (Ctrl+L)"
    };
    let select_pill = button(
        row![
            icon(Icon::Cpu, theme::ICON_SM, theme::p().text_muted),
            text(prompt_label)
                .size(12)
                .color(theme::p().text_secondary)
                .wrapping(text::Wrapping::None),
            icon(Icon::ChevronDown, 12.0, theme::p().text_muted),
        ]
        .spacing(6)
        .align_y(Center),
    )
    .padding([5, 10])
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
        let reload_label = format!("Reload {}", truncate(&last.display_name, 12));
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
        .padding([5, 10])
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
