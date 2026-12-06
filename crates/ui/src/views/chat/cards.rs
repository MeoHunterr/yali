use iced::keyboard::{Key, key::Named};
use iced::widget::{
    Space, button, column, container, hover, markdown, row, scrollable, space, text, text_editor,
    tooltip,
};
use iced::{Center, Element, Fill, Font};
use yali_core::Role;

use crate::icons::{Icon, icon};
use crate::message::UiMessage;
use crate::state::{ActiveStream, AppState, MessageEntry};
use crate::theme;
use crate::views::chat::markdown_view::StudioMarkdownViewer;
use crate::views::widgets::{Tone, icon_button, icon_tag, text_button, with_tooltip, wrapped};

const ACTION_STRIP_HEIGHT: f32 = 28.0;
const LIVE_REASONING_MAX_HEIGHT: f32 = 220.0;
const DONE_REASONING_MAX_HEIGHT: f32 = 360.0;

pub(crate) fn render_entry<'a>(
    state: &'a AppState,
    entry: &'a MessageEntry,
    md_settings: markdown::Settings,
) -> Element<'a, UiMessage> {
    match entry.message.role {
        Role::User => render_user_message(state, entry),
        Role::System => text!("System · {}", entry.message.content)
            .wrapping(text::Wrapping::WordOrGlyph)
            .size(12)
            .color(theme::p().text_muted)
            .into(),
        Role::Assistant => render_assistant_message(state, entry, md_settings),
    }
}

fn with_hover_actions<'a>(
    content: Element<'a, UiMessage>,
    actions: Element<'a, UiMessage>,
    align_end: bool,
) -> Element<'a, UiMessage> {
    let base = column![content, Space::new().height(ACTION_STRIP_HEIGHT)].width(Fill);
    let strip = container(actions)
        .width(Fill)
        .height(Fill)
        .align_bottom(Fill);
    let strip = if align_end {
        strip.align_right(Fill)
    } else {
        strip.align_left(Fill)
    };
    hover(base, strip)
}

fn copy_action<'a>(state: &AppState, entry: &'a MessageEntry) -> Element<'a, UiMessage> {
    let copied = state.studio.last_copied_message_id.as_ref() == Some(&entry.message.id);
    icon_button(
        if copied { Icon::Check } else { Icon::Copy },
        if copied { "Copied" } else { "Copy" },
        Some(UiMessage::CopyMessage(entry.message.id.clone())),
    )
}

fn render_user_message<'a>(state: &'a AppState, entry: &'a MessageEntry) -> Element<'a, UiMessage> {
    let is_editing = state.studio.editing_message_id.as_ref() == Some(&entry.message.id);
    if is_editing {
        return render_inline_user_editor(state);
    }
    let mut body = column![].spacing(6);
    if !entry.message.images.is_empty() {
        let tags = entry
            .message
            .images
            .iter()
            .map(|img| icon_tag(Icon::Eye, img.filename.as_str(), theme::p().text_secondary));
        body = body.push(row(tags).spacing(6).wrap());
    }
    body = body.push(
        text(&entry.message.content)
            .size(14.5)
            .wrapping(text::Wrapping::WordOrGlyph)
            .color(theme::p().text),
    );
    let bubble = row![
        space::horizontal().width(iced::FillPortion(1)),
        container(body)
            .padding([10, 14])
            .max_width(620)
            .style(theme::user_bubble),
    ];

    let busy = state.is_streaming();
    let actions = row![
        icon_button(
            Icon::Pencil,
            "Edit & regenerate",
            (!busy).then(|| UiMessage::BeginEditMessage(entry.message.id.clone())),
        ),
        icon_button(
            Icon::Fork,
            "Fork from here",
            (!busy).then(|| UiMessage::ForkConversationHere(entry.message.id.clone())),
        ),
        copy_action(state, entry),
    ]
    .spacing(2);
    with_hover_actions(bubble.into(), actions.into(), true)
}

fn render_inline_user_editor(state: &AppState) -> Element<'_, UiMessage> {
    container(
        column![
            text_editor(&state.studio.edit_draft_content)
                .placeholder("Edit message… (Ctrl+Enter to save & regenerate)")
                .on_action(UiMessage::EditDraftAction)
                .key_binding(inline_edit_key_binding)
                .min_height(64.0)
                .max_height(220.0)
                .size(14)
                .padding([8, 10])
                .style(theme::studio_text_editor),
            row![
                text("Ctrl+Enter to save · Esc to cancel")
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
                    "Save & regenerate",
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

fn render_assistant_message<'a>(
    state: &'a AppState,
    entry: &'a MessageEntry,
    md_settings: markdown::Settings,
) -> Element<'a, UiMessage> {
    let live_stream = state
        .active_stream
        .as_ref()
        .filter(|s| s.assistant_message_id == entry.message.id);
    let is_live = live_stream.is_some();
    let header = assistant_header(entry, live_stream);

    let live_reasoning = live_stream
        .map(|s| s.live_reasoning.as_str())
        .filter(|r| !r.is_empty())
        .or_else(|| {
            entry
                .message
                .reasoning_content
                .as_deref()
                .filter(|r| !r.is_empty())
        });
    let live_text = live_stream.map_or(entry.message.content.as_str(), |s| s.live_content.as_str());
    let reasoning_expanded = live_stream.map_or(entry.reasoning_expanded, |s| s.reasoning_expanded);
    let pending_tail = live_stream
        .map(|s| s.pending_markdown.as_str())
        .filter(|p| !p.is_empty());

    let mut items = column![header].spacing(theme::SPACE_SM).width(Fill);
    if let Some(reasoning) = live_reasoning {
        items = items.push(render_reasoning_block(
            &entry.message.id,
            reasoning,
            reasoning_expanded,
            is_live && live_text.is_empty(),
            is_live,
        ));
    }
    if live_text.is_empty() && is_live {
        items = items.push(text("Generating…").size(13.5).color(theme::p().text_muted));
    } else if !entry.markdown.items().is_empty() {
        let viewer = StudioMarkdownViewer::new(&entry.message.id, state.last_copied_code.as_ref());
        items = items.push(markdown::view_with(
            entry.markdown.items(),
            md_settings,
            &viewer,
        ));
    } else if !live_text.is_empty() && pending_tail.is_none() {
        items = items.push(wrapped(live_text).size(14.5).color(theme::p().text));
    }

    if let Some(tail) = pending_tail {
        items = items.push(render_streaming_code_tail(tail));
    }

    if is_live {
        return items.into();
    }
    with_hover_actions(items.into(), assistant_actions(state, entry), false)
}

fn render_streaming_code_tail(tail: &str) -> Element<'_, UiMessage> {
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

fn assistant_header<'a>(
    entry: &'a MessageEntry,
    live_stream: Option<&'a ActiveStream>,
) -> Element<'a, UiMessage> {
    let metrics = match live_stream {
        Some(s) if s.delta_chunks > 0 => Some((
            format!("{:.1} tok/s · {} tok", s.live_tps, s.delta_chunks),
            theme::p().accent,
        )),
        Some(s) => Some((format!("{:.1} tok/s", s.live_tps), theme::p().accent)),
        None => entry.message.metrics.as_ref().map(|m| {
            (
                format!(
                    "{:.1} tok/s · {} tok",
                    m.tokens_per_second, m.completion_tokens
                ),
                theme::p().text_muted,
            )
        }),
    };
    let mut header = row![
        icon(Icon::Sparkles, 13.0, theme::p().accent),
        text("Assistant").size(12).color(theme::p().text_secondary),
    ]
    .spacing(6)
    .align_y(Center);
    if let Some((label, tint)) = metrics {
        header = header.push(text(label).size(11).font(Font::MONOSPACE).color(tint));
    }
    header.into()
}

fn assistant_actions<'a>(state: &AppState, entry: &'a MessageEntry) -> Element<'a, UiMessage> {
    let busy = state.is_streaming();
    row![
        icon_button(
            Icon::Refresh,
            "Regenerate",
            (!busy).then(|| UiMessage::RegenerateResponse(entry.message.id.clone())),
        ),
        icon_button(
            Icon::Fork,
            "Fork from here",
            (!busy).then(|| UiMessage::ForkConversationHere(entry.message.id.clone())),
        ),
        copy_action(state, entry),
    ]
    .spacing(2)
    .into()
}

fn render_reasoning_block<'a>(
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
