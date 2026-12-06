use iced::widget::{column, container, markdown, row, space, text};
use iced::{Center, Element, Fill, Font};
use yali_core::Role;

use crate::icons::{Icon, icon};
use crate::message::UiMessage;
use crate::state::{ActiveStream, AppState, MessageEntry};
use crate::theme;
use crate::views::chat::card_parts::{
    render_inline_user_editor, render_reasoning_block, render_streaming_code_tail,
};
use crate::views::chat::markdown_view::StudioMarkdownViewer;
use crate::views::widgets::{icon_button, icon_tag, wrapped};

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

fn with_visible_actions<'a>(
    content: Element<'a, UiMessage>,
    actions: Element<'a, UiMessage>,
    align_end: bool,
) -> Element<'a, UiMessage> {
    let bar = if align_end {
        container(actions).width(Fill).align_right(Fill)
    } else {
        container(actions).width(Fill).align_left(Fill)
    };
    column![content, bar]
        .spacing(theme::SPACE_XS)
        .width(Fill)
        .into()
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
    if !entry.retrieval_badges.is_empty() {
        let badges = entry
            .retrieval_badges
            .iter()
            .map(|label| icon_tag(Icon::Search, label.as_str(), theme::p().accent_hover));
        body = body.push(row(badges).spacing(6).wrap());
    }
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
        copy_action(state, entry),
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
    ]
    .spacing(2);
    with_visible_actions(bubble.into(), actions.into(), true)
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
    with_visible_actions(items.into(), assistant_actions(state, entry), false)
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
        copy_action(state, entry),
        icon_button(
            Icon::Refresh,
            "Regenerate",
            (!busy).then(|| UiMessage::RegenerateResponse(entry.message.id.clone())),
        ),
        icon_button(
            Icon::Play,
            "Continue",
            (!busy).then(|| UiMessage::ContinueResponse(entry.message.id.clone())),
        ),
        icon_button(
            Icon::Fork,
            "Fork from here",
            (!busy).then(|| UiMessage::ForkConversationHere(entry.message.id.clone())),
        ),
    ]
    .spacing(2)
    .into()
}
