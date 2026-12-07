use iced::widget::{Space, column, container, markdown, mouse_area, row, space, text};
use iced::{Center, Element, Fill, Font, Length};
use yali_core::{Role, SiblingNav};

use crate::icons::{Icon, icon};
use crate::message::UiMessage;
use crate::settings_types::MessageLayoutStyle;
use crate::state::{ActiveStream, AppState, MessageEntry};
use crate::theme;
use crate::views::chat::card_parts::{
    format_metrics_summary, render_inline_user_editor, render_reasoning_block,
    render_streaming_code_tail,
};
use crate::views::chat::markdown_view::StudioMarkdownViewer;
use crate::views::widgets::{action_icon_button, icon_tag, single_line, wrapped};

const ACTION_ROW_HEIGHT: f32 = 24.0;
const PROSE_LINE_HEIGHT: text::LineHeight = text::LineHeight::Relative(1.48);

pub(crate) fn render_entry<'a>(
    state: &'a AppState,
    entry: &'a MessageEntry,
    md_settings: markdown::Settings,
    is_last_completed_assistant: bool,
) -> Element<'a, UiMessage> {
    let is_hovered = state.layout.hovered_message_id.as_ref() == Some(&entry.message.id);
    match entry.message.role {
        Role::User => render_user_message(state, entry, is_hovered),
        Role::System => text!("System · {}", entry.message.content)
            .wrapping(text::Wrapping::WordOrGlyph)
            .size(12)
            .color(theme::p().text_muted)
            .into(),
        Role::Assistant => {
            let show_actions = is_hovered || is_last_completed_assistant;
            render_assistant_message(state, entry, md_settings, show_actions)
        }
    }
}

fn with_hover_actions<'a>(
    message_id: yali_core::MessageId,
    content: Element<'a, UiMessage>,
    bar: Option<Element<'a, UiMessage>>,
    align_end: bool,
) -> Element<'a, UiMessage> {
    let slot: Element<'a, UiMessage> = match bar {
        Some(el) if align_end => container(el)
            .width(Fill)
            .height(Length::Fixed(ACTION_ROW_HEIGHT))
            .align_right(Fill)
            .align_y(Center)
            .into(),
        Some(el) => container(el)
            .width(Fill)
            .height(Length::Fixed(ACTION_ROW_HEIGHT))
            .align_left(Fill)
            .align_y(Center)
            .into(),
        None => Space::new()
            .width(Fill)
            .height(Length::Fixed(ACTION_ROW_HEIGHT))
            .into(),
    };
    let card = column![content, slot].spacing(theme::SPACE_XS).width(Fill);
    mouse_area(card)
        .on_enter(UiMessage::HoverMessage(message_id.clone()))
        .on_exit(UiMessage::UnhoverMessage(message_id))
        .into()
}

fn sibling_switcher<'a>(nav: &'a SiblingNav, busy: bool) -> Element<'a, UiMessage> {
    let counter = format!("{} / {}", nav.index + 1, nav.total);
    row![
        action_icon_button(
            Icon::ChevronLeft,
            "Previous version",
            (!busy)
                .then(|| nav.prev_id.clone())
                .flatten()
                .map(UiMessage::SwitchBranch),
        ),
        single_line(counter)
            .size(11)
            .font(Font::MONOSPACE)
            .color(theme::p().text_secondary),
        action_icon_button(
            Icon::ChevronRight,
            "Next version",
            (!busy)
                .then(|| nav.next_id.clone())
                .flatten()
                .map(UiMessage::SwitchBranch),
        ),
    ]
    .spacing(2)
    .align_y(Center)
    .into()
}

fn copy_action<'a>(state: &AppState, entry: &'a MessageEntry) -> Element<'a, UiMessage> {
    let copied = state.studio.last_copied_message_id.as_ref() == Some(&entry.message.id);
    action_icon_button(
        if copied { Icon::Check } else { Icon::Copy },
        if copied { "Copied" } else { "Copy" },
        Some(UiMessage::CopyMessage(entry.message.id.clone())),
    )
}

fn render_user_message<'a>(
    state: &'a AppState,
    entry: &'a MessageEntry,
    show_actions: bool,
) -> Element<'a, UiMessage> {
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
    let font_px = state.settings.chat_font_scale.px();
    body = body.push(
        text(&entry.message.content)
            .size(font_px)
            .line_height(PROSE_LINE_HEIGHT)
            .wrapping(text::Wrapping::WordOrGlyph)
            .color(theme::p().text),
    );
    let is_block = state.settings.message_layout_style == MessageLayoutStyle::Block;
    let content = wrap_user_shell(body.into(), is_block);
    let bar = compose_action_bar(
        entry.sibling_nav.as_ref(),
        state.is_streaming(),
        show_actions.then(|| user_actions(state, entry)),
    );
    with_hover_actions(entry.message.id.clone(), content, bar, !is_block)
}

fn wrap_user_shell<'a>(body: Element<'a, UiMessage>, is_block: bool) -> Element<'a, UiMessage> {
    if is_block {
        container(
            column![
                single_line("You")
                    .size(11.5)
                    .font(theme::SEMIBOLD)
                    .color(theme::p().text_muted),
                body,
            ]
            .spacing(4),
        )
        .width(Fill)
        .padding([10, 14])
        .style(theme::recessed_box)
        .into()
    } else {
        row![
            space::horizontal().width(iced::FillPortion(1)),
            container(body)
                .padding([10, 14])
                .max_width(620)
                .style(theme::user_bubble),
        ]
        .into()
    }
}

fn compose_action_bar<'a>(
    sibling_nav: Option<&'a SiblingNav>,
    busy: bool,
    actions: Option<Element<'a, UiMessage>>,
) -> Option<Element<'a, UiMessage>> {
    match (sibling_nav, actions) {
        (None, None) => None,
        (Some(nav), None) => Some(sibling_switcher(nav, busy)),
        (None, Some(acts)) => Some(acts),
        (Some(nav), Some(acts)) => Some(
            row![sibling_switcher(nav, busy), acts]
                .spacing(6)
                .align_y(Center)
                .into(),
        ),
    }
}

fn user_actions<'a>(state: &AppState, entry: &'a MessageEntry) -> Element<'a, UiMessage> {
    let busy = state.is_streaming();
    row![
        copy_action(state, entry),
        action_icon_button(
            Icon::Pencil,
            "Edit & branch",
            (!busy).then(|| UiMessage::BeginEditMessage(entry.message.id.clone())),
        ),
        action_icon_button(
            Icon::Fork,
            "Clone active branch to new conversation",
            (!busy).then(|| UiMessage::ForkConversationHere(entry.message.id.clone())),
        ),
    ]
    .spacing(2)
    .into()
}

fn render_assistant_message<'a>(
    state: &'a AppState,
    entry: &'a MessageEntry,
    md_settings: markdown::Settings,
    show_actions: bool,
) -> Element<'a, UiMessage> {
    let live_stream = state
        .active_stream
        .as_ref()
        .filter(|s| s.assistant_message_id == entry.message.id);
    let is_live = live_stream.is_some();
    let header = assistant_header(entry, live_stream, state.settings.show_message_telemetry);
    let items = build_assistant_body(state, entry, live_stream, header, md_settings);
    let content = if state.settings.message_layout_style == MessageLayoutStyle::Block {
        container(items)
            .width(Fill)
            .padding([12, 14])
            .style(theme::user_bubble)
            .into()
    } else {
        items
    };
    let bar = if is_live {
        None
    } else {
        compose_action_bar(
            entry.sibling_nav.as_ref(),
            state.is_streaming(),
            show_actions.then(|| assistant_actions(state, entry)),
        )
    };
    with_hover_actions(entry.message.id.clone(), content, bar, false)
}

fn build_assistant_body<'a>(
    state: &'a AppState,
    entry: &'a MessageEntry,
    live_stream: Option<&'a ActiveStream>,
    header: Element<'a, UiMessage>,
    md_settings: markdown::Settings,
) -> Element<'a, UiMessage> {
    let is_live = live_stream.is_some();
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
    if let Some(prose) =
        render_assistant_prose(state, entry, live_text, is_live, pending_tail, md_settings)
    {
        items = items.push(prose);
    }
    if state.settings.render_markdown_by_default
        && let Some(tail) = pending_tail
    {
        items = items.push(render_streaming_code_tail(tail));
    }
    items.into()
}

fn render_assistant_prose<'a>(
    state: &'a AppState,
    entry: &'a MessageEntry,
    live_text: &'a str,
    is_live: bool,
    pending_tail: Option<&'a str>,
    md_settings: markdown::Settings,
) -> Option<Element<'a, UiMessage>> {
    let font_px = state.settings.chat_font_scale.px();
    if live_text.is_empty() && is_live {
        Some(
            text("Generating…")
                .size(13.5)
                .color(theme::p().text_muted)
                .into(),
        )
    } else if !state.settings.render_markdown_by_default {
        Some(
            wrapped(live_text)
                .size(font_px)
                .line_height(PROSE_LINE_HEIGHT)
                .font(Font::MONOSPACE)
                .color(theme::p().text)
                .into(),
        )
    } else if !entry.markdown.items().is_empty() {
        let viewer = StudioMarkdownViewer::new(&entry.message.id, state.last_copied_code.as_ref());
        Some(markdown::view_with(
            entry.markdown.items(),
            md_settings,
            &viewer,
        ))
    } else if !live_text.is_empty() && pending_tail.is_none() {
        Some(
            wrapped(live_text)
                .size(font_px)
                .line_height(PROSE_LINE_HEIGHT)
                .color(theme::p().text)
                .into(),
        )
    } else {
        None
    }
}

fn assistant_header<'a>(
    entry: &'a MessageEntry,
    live_stream: Option<&'a ActiveStream>,
    show_telemetry: bool,
) -> Element<'a, UiMessage> {
    let speaker = entry
        .message
        .model_label
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Assistant");
    let mut header = row![
        icon(Icon::Sparkles, 13.0, theme::p().accent),
        single_line(speaker)
            .size(12)
            .font(theme::SEMIBOLD)
            .color(theme::p().text_secondary),
    ]
    .spacing(6)
    .align_y(Center);
    if show_telemetry && let Some((label, tint)) = format_metrics_summary(entry, live_stream) {
        header = header.push(
            single_line(format!("· {label}"))
                .size(11)
                .font(Font::MONOSPACE)
                .color(tint),
        );
    }
    header.into()
}

fn assistant_actions<'a>(state: &AppState, entry: &'a MessageEntry) -> Element<'a, UiMessage> {
    let busy = state.is_streaming();
    row![
        copy_action(state, entry),
        action_icon_button(
            Icon::Refresh,
            "Regenerate (new branch)",
            (!busy).then(|| UiMessage::RegenerateResponse(entry.message.id.clone())),
        ),
        action_icon_button(
            Icon::Play,
            "Continue",
            (!busy).then(|| UiMessage::ContinueResponse(entry.message.id.clone())),
        ),
        action_icon_button(
            Icon::Fork,
            "Clone active branch to new conversation",
            (!busy).then(|| UiMessage::ForkConversationHere(entry.message.id.clone())),
        ),
    ]
    .spacing(2)
    .into()
}
