use iced::widget::{
    Space, button, column, container, hover, markdown, row, space, text, text_input, tooltip,
};
use iced::{Center, Element, Fill, Font};
use yali_core::Role;

use crate::icons::{Icon, icon};
use crate::message::UiMessage;
use crate::state::{AppState, MessageEntry};
use crate::theme;
use crate::views::widgets::{Tone, icon_button, icon_tag, text_button, with_tooltip, wrapped};

const ACTION_STRIP_HEIGHT: f32 = 28.0;

pub(crate) struct StudioMarkdownViewer<'a> {
    pub copied_code: Option<&'a str>,
}

impl<'a> markdown::Viewer<'a, UiMessage> for StudioMarkdownViewer<'a> {
    fn on_link_click(url: markdown::Uri) -> UiMessage {
        UiMessage::MarkdownLinkClicked(url)
    }

    fn code_block(
        &self,
        settings: markdown::Settings,
        language: Option<&'a str>,
        code: &'a str,
        lines: &'a [markdown::Text],
    ) -> Element<'a, UiMessage> {
        let lang_label = language.filter(|s| !s.is_empty()).unwrap_or("code");
        let copied = self.copied_code == Some(code);
        let (copy_icon, copy_label) = if copied {
            (Icon::Check, "Copied")
        } else {
            (Icon::Copy, "Copy")
        };
        let header = container(
            row![
                text(lang_label).size(11).font(Font::MONOSPACE),
                space::horizontal(),
                button(
                    row![
                        icon(copy_icon, 12.0, theme::p().text_secondary),
                        text(copy_label).size(11)
                    ]
                    .spacing(5)
                    .align_y(Center),
                )
                .padding([3, 8])
                .style(theme::ghost_button)
                .on_press(UiMessage::CopyCode(code.to_owned())),
            ]
            .align_y(Center),
        )
        .width(Fill)
        .padding(theme::pad(4.0, 6.0, 0.0, 12.0))
        .style(theme::code_header);

        let body = markdown::code_block(settings, lines, Self::on_link_click);
        container(column![header, container(body).padding([0, 4])])
            .width(Fill)
            .style(theme::code_shell)
            .into()
    }
}

pub(crate) fn render_entry<'a>(
    state: &'a AppState,
    entry: &'a MessageEntry,
    md_settings: markdown::Settings,
    viewer: &StudioMarkdownViewer<'a>,
) -> Element<'a, UiMessage> {
    match entry.message.role {
        Role::User => render_user_message(state, entry),
        Role::System => text!("System · {}", entry.message.content)
            .wrapping(text::Wrapping::WordOrGlyph)
            .size(12)
            .color(theme::p().text_muted)
            .into(),
        Role::Assistant => render_assistant_message(state, entry, md_settings, viewer),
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
        Some(UiMessage::CopyMessage {
            message_id: entry.message.id.clone(),
            content: entry.message.content.clone(),
        }),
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
        body = body.push(row(tags).spacing(6));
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
            text_input("Edit message…", &state.studio.edit_draft_input)
                .on_input(UiMessage::EditDraftChanged)
                .on_submit(UiMessage::ConfirmEditAndRegenerate)
                .size(14)
                .padding([8, 10])
                .style(theme::studio_text_input),
            row![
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

fn render_assistant_message<'a>(
    state: &'a AppState,
    entry: &'a MessageEntry,
    md_settings: markdown::Settings,
    viewer: &StudioMarkdownViewer<'a>,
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

    let mut items = column![header].spacing(theme::SPACE_SM).width(Fill);
    if let Some(reasoning) = live_reasoning {
        items = items.push(render_reasoning_block(
            &entry.message.id,
            reasoning,
            reasoning_expanded,
            is_live && live_text.is_empty(),
        ));
    }
    if live_text.is_empty() && is_live {
        items = items.push(text("Generating…").size(13.5).color(theme::p().text_muted));
    } else if !entry.markdown.items().is_empty() {
        items = items.push(markdown::view_with(
            entry.markdown.items(),
            md_settings,
            viewer,
        ));
    } else if !live_text.is_empty() {
        items = items.push(wrapped(live_text).size(14.5).color(theme::p().text));
    }

    if is_live {
        return items.into();
    }
    with_hover_actions(items.into(), assistant_actions(state, entry), false)
}

fn assistant_header<'a>(
    entry: &'a MessageEntry,
    live_stream: Option<&'a crate::state::ActiveStream>,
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
    column![
        toggle,
        container(
            wrapped(reasoning)
                .size(12.5)
                .font(Font::MONOSPACE)
                .color(theme::p().text_secondary),
        )
        .width(Fill)
        .padding([10, 12])
        .style(theme::reasoning_panel),
    ]
    .spacing(theme::SPACE_XS)
    .into()
}
