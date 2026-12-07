use iced::keyboard::{Key, key::Named};
use iced::widget::{button, column, container, row, scrollable, space, text, text_editor, tooltip};
use iced::{Center, Element, Fill, Font};

use crate::icons::{Icon, icon};
use crate::message::UiMessage;
use crate::state::{ActiveStream, AppState, MessageEntry};
use crate::theme;
use crate::views::widgets::{Tone, text_button, with_tooltip, wrapped};

const LIVE_REASONING_MAX_HEIGHT: f32 = 220.0;
const DONE_REASONING_MAX_HEIGHT: f32 = 360.0;

pub(crate) fn render_inline_user_editor(state: &AppState) -> Element<'_, UiMessage> {
    container(
        column![
            text_editor(&state.studio.edit_draft_content)
                .placeholder("Edit message… (Ctrl+Enter to save & submit new branch)")
                .on_action(UiMessage::EditDraftAction)
                .key_binding(inline_edit_key_binding)
                .min_height(64.0)
                .max_height(220.0)
                .size(14)
                .padding([8, 10])
                .style(theme::studio_text_editor),
            row![
                text("Ctrl+Enter to branch · Esc to cancel")
                    .size(11)
                    .color(theme::p().text_muted),
                space::horizontal(),
                text_button("Cancel", Tone::Ghost, Some(UiMessage::CancelEditMessage)),
                text_button(
                    "Fork & run",
                    Tone::Subtle,
                    Some(UiMessage::ForkEditAndRegenerate)
                ),
                text_button(
                    "Save & Submit",
                    Tone::Primary,
                    Some(UiMessage::ConfirmEditAndRegenerate)
                ),
            ]
            .spacing(theme::SPACE_XS)
            .align_y(Center),
        ]
        .spacing(theme::SPACE_SM),
    )
    .padding(theme::SPACE_MD)
    .style(theme::user_bubble)
    .into()
}

fn inline_edit_key_binding(
    key_press: text_editor::KeyPress,
) -> Option<text_editor::Binding<UiMessage>> {
    if !matches!(key_press.status, text_editor::Status::Focused { .. }) {
        return None;
    }
    match key_press.key.as_ref() {
        Key::Named(Named::Escape) => {
            Some(text_editor::Binding::Custom(UiMessage::CancelEditMessage))
        }
        Key::Named(Named::Enter)
            if (key_press.modifiers.command() || key_press.modifiers.control())
                && !key_press.modifiers.alt() =>
        {
            Some(text_editor::Binding::Custom(
                UiMessage::ConfirmEditAndRegenerate,
            ))
        }
        _ => text_editor::Binding::from_key_press(key_press),
    }
}

pub(crate) fn render_streaming_code_tail(tail: &str) -> Element<'_, UiMessage> {
    container(
        wrapped(tail)
            .size(13)
            .font(Font::MONOSPACE)
            .color(theme::p().text),
    )
    .width(Fill)
    .padding([10, 12])
    .style(theme::code_shell)
    .into()
}

pub(crate) fn render_reasoning_block<'a>(
    message_id: &yali_core::MessageId,
    reasoning: &'a str,
    expanded: bool,
    actively_thinking: bool,
    is_live: bool,
) -> Element<'a, UiMessage> {
    let chevron = if expanded {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    let status = if actively_thinking {
        "Thinking…"
    } else {
        "Thought process"
    };
    let toggle = button(
        row![
            icon(chevron, 12.0, theme::p().text_muted),
            text(status).size(12).color(theme::p().text_secondary),
        ]
        .spacing(6)
        .align_y(Center),
    )
    .padding([4, 8])
    .style(theme::ghost_button)
    .on_press(UiMessage::ToggleReasoning(message_id.clone()));
    let toggle = with_tooltip(toggle, "Show / hide reasoning", tooltip::Position::Right);

    if !expanded {
        return toggle;
    }
    let max_h = if is_live {
        LIVE_REASONING_MAX_HEIGHT
    } else {
        DONE_REASONING_MAX_HEIGHT
    };
    let body = scrollable(
        container(
            wrapped(reasoning)
                .size(12.5)
                .font(Font::MONOSPACE)
                .color(theme::p().text_secondary),
        )
        .width(Fill)
        .padding([10, 12]),
    )
    .style(theme::studio_scrollable);
    column![
        toggle,
        container(body)
            .width(Fill)
            .max_height(max_h)
            .style(theme::reasoning_panel),
    ]
    .spacing(theme::SPACE_XS)
    .into()
}

pub(crate) fn format_metrics_summary(
    entry: &MessageEntry,
    live_stream: Option<&ActiveStream>,
) -> Option<(String, iced::Color)> {
    match live_stream {
        Some(s) => {
            let ttft = s
                .live_ttft_ms()
                .map_or_else(String::new, |ms| format!("TTFT {ms}ms · "));
            let tail = if s.delta_chunks > 0 {
                format!("{ttft}{:.1} tok/s · {} tok", s.live_tps, s.delta_chunks)
            } else {
                format!("{ttft}{:.1} tok/s", s.live_tps)
            };
            Some((tail, theme::p().accent))
        }
        None => entry.message.metrics.as_ref().map(|m| {
            let ttft = m
                .ttft_ms
                .map_or_else(String::new, |ms| format!("TTFT {ms}ms · "));
            (
                format!(
                    "{ttft}{:.1} tok/s · {} tok",
                    m.tokens_per_second, m.completion_tokens
                ),
                theme::p().text_muted,
            )
        }),
    }
}
