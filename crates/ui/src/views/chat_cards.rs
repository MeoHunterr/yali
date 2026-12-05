use iced::Font;
use iced::widget::{button, column, container, markdown, row, space, text, text_input};
use iced::{Center, Element, Fill};
use yali_core::Role;

use crate::message::UiMessage;
use crate::state::{ActiveStream, AppState, MessageEntry};
use crate::theme;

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
        let copy_label = if self.copied_code == Some(code) {
            "Copied ✓"
        } else {
            "Copy"
        };
        let header = container(
            row![
                text(lang_label)
                    .size(11)
                    .font(Font::MONOSPACE)
                    .color(theme::TEXT_SECONDARY),
                space::horizontal(),
                button(text(copy_label).size(11))
                    .padding([3, 8])
                    .style(theme::subtle_button)
                    .on_press(UiMessage::CopyCode(code.to_owned())),
            ]
            .align_y(Center),
        )
        .width(Fill)
        .padding([5, 10])
        .style(theme::code_header);

        let body = markdown::code_block(settings, lines, Self::on_link_click);
        container(column![header, body])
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
        Role::User => render_user_card(state, entry),
        Role::System => container(
            text!("System: {}", entry.message.content)
                .size(12)
                .color(theme::TEXT_MUTED),
        )
        .width(Fill)
        .padding([6, 12])
        .style(theme::reasoning_panel)
        .into(),
        Role::Assistant => render_assistant_card(state, entry, md_settings, viewer),
    }
}

fn render_user_card<'a>(state: &'a AppState, entry: &'a MessageEntry) -> Element<'a, UiMessage> {
    let is_editing = state.studio.editing_message_id.as_ref() == Some(&entry.message.id);
    let mut body_items: Vec<Element<'a, UiMessage>> =
        vec![render_user_header(state, entry, is_editing)];

    if !entry.message.images.is_empty() {
        let badges = entry.message.images.iter().map(|img| {
            container(text!("🖼 {}", img.filename).size(11))
                .padding([2, 8])
                .style(theme::pill_badge(theme::ACCENT))
                .into()
        });
        body_items.push(row(badges).spacing(6).into());
    }

    if is_editing {
        body_items.push(render_inline_user_editor(state));
    } else {
        body_items.push(
            text(&entry.message.content)
                .size(14.5)
                .color(theme::TEXT_PRIMARY)
                .into(),
        );
    }

    container(column(body_items).spacing(6))
        .width(Fill)
        .padding(theme::SPACE_MD)
        .style(theme::user_bubble)
        .into()
}

fn render_user_header<'a>(
    state: &'a AppState,
    entry: &'a MessageEntry,
    is_editing: bool,
) -> Element<'a, UiMessage> {
    let is_copied = state.studio.last_copied_message_id.as_ref() == Some(&entry.message.id);
    let busy = state.is_streaming();
    row![
        text("You").size(11).color(theme::ACCENT),
        space::horizontal(),
        button(text("Edit").size(11))
            .padding([2, 7])
            .style(theme::ghost_button)
            .on_press_maybe(
                (!busy && !is_editing)
                    .then(|| UiMessage::BeginEditMessage(entry.message.id.clone()))
            ),
        button(text("Fork Here").size(11))
            .padding([2, 7])
            .style(theme::ghost_button)
            .on_press_maybe(
                (!busy).then(|| UiMessage::ForkConversationHere(entry.message.id.clone()))
            ),
        button(text(if is_copied { "Copied ✓" } else { "Copy" }).size(11))
            .padding([2, 7])
            .style(theme::ghost_button)
            .on_press(UiMessage::CopyMessage {
                message_id: entry.message.id.clone(),
                content: entry.message.content.clone(),
            }),
    ]
    .spacing(4)
    .align_y(Center)
    .into()
}

fn render_inline_user_editor(state: &AppState) -> Element<'_, UiMessage> {
    column![
        text_input("Edit user message…", &state.studio.edit_draft_input)
            .on_input(UiMessage::EditDraftChanged)
            .on_submit(UiMessage::ConfirmEditAndRegenerate)
            .size(13.5)
            .padding([7, 10])
            .style(theme::studio_text_input),
        row![
            space::horizontal(),
            button(text("Cancel").size(11.5))
                .padding([4, 10])
                .style(theme::ghost_button)
                .on_press(UiMessage::CancelEditMessage),
            button(text("Fork & Run").size(11.5))
                .padding([4, 10])
                .style(theme::subtle_button)
                .on_press(UiMessage::ForkEditAndRegenerate),
            button(text("Save & Regenerate").size(11.5))
                .padding([4, 12])
                .style(theme::primary_button)
                .on_press(UiMessage::ConfirmEditAndRegenerate),
        ]
        .spacing(theme::SPACE_XS)
        .align_y(Center),
    ]
    .spacing(theme::SPACE_XS)
    .into()
}

fn render_assistant_card<'a>(
    state: &'a AppState,
    entry: &'a MessageEntry,
    md_settings: markdown::Settings,
    viewer: &StudioMarkdownViewer<'a>,
) -> Element<'a, UiMessage> {
    let active_stream = state.active_stream.as_ref();
    let is_live = active_stream.is_some_and(|s| s.assistant_message_id == entry.message.id);
    let mut items: Vec<Element<'a, UiMessage>> = vec![render_assistant_header(
        state,
        entry,
        active_stream,
        is_live,
    )];

    if let Some(reasoning) = entry
        .message
        .reasoning_content
        .as_deref()
        .filter(|r| !r.is_empty())
    {
        items.push(render_reasoning_block(entry, reasoning, is_live));
    }

    if entry.message.content.is_empty() && is_live {
        items.push(text("Generating…").size(13).color(theme::TEXT_MUTED).into());
    } else if !entry.markdown.items().is_empty() {
        items.push(markdown::view_with(
            entry.markdown.items(),
            md_settings,
            viewer,
        ));
    }

    container(column(items).spacing(theme::SPACE_SM))
        .width(Fill)
        .padding(theme::SPACE_MD)
        .style(theme::assistant_card)
        .into()
}

fn render_assistant_header<'a>(
    state: &'a AppState,
    entry: &'a MessageEntry,
    active_stream: Option<&ActiveStream>,
    is_live: bool,
) -> Element<'a, UiMessage> {
    let badge_text = if let Some(s) = active_stream.filter(|_| is_live) {
        Some((format!("{:.1} tok/s", s.live_tps), theme::ACCENT))
    } else {
        entry.message.metrics.as_ref().map(|m| {
            (
                format!(
                    "{:.1} tok/s · {} tok",
                    m.tokens_per_second, m.completion_tokens
                ),
                theme::SUCCESS,
            )
        })
    };

    let mut top_row = row![text("Assistant").size(11).color(theme::TEXT_SECONDARY)]
        .spacing(theme::SPACE_SM)
        .align_y(Center);
    if let Some((label, tint)) = badge_text {
        top_row = top_row.push(
            container(text(label).size(11))
                .padding([2, 8])
                .style(theme::pill_badge(tint)),
        );
    }
    top_row = top_row.push(space::horizontal());

    if !is_live {
        top_row = top_row.push(render_assistant_actions(state, entry));
    }
    top_row.into()
}

fn render_assistant_actions<'a>(
    state: &'a AppState,
    entry: &'a MessageEntry,
) -> Element<'a, UiMessage> {
    let busy = state.is_streaming();
    let is_copied = state.studio.last_copied_message_id.as_ref() == Some(&entry.message.id);
    row![
        button(text("Regenerate").size(11))
            .padding([2, 7])
            .style(theme::ghost_button)
            .on_press_maybe(
                (!busy).then(|| UiMessage::RegenerateResponse(entry.message.id.clone()))
            ),
        button(text("Fork Here").size(11))
            .padding([2, 7])
            .style(theme::ghost_button)
            .on_press_maybe(
                (!busy).then(|| UiMessage::ForkConversationHere(entry.message.id.clone()))
            ),
        button(text(if is_copied { "Copied ✓" } else { "Copy" }).size(11))
            .padding([2, 7])
            .style(theme::ghost_button)
            .on_press(UiMessage::CopyMessage {
                message_id: entry.message.id.clone(),
                content: entry.message.content.clone(),
            }),
    ]
    .spacing(4)
    .align_y(Center)
    .into()
}

fn render_reasoning_block<'a>(
    entry: &'a MessageEntry,
    reasoning: &'a str,
    is_live: bool,
) -> Element<'a, UiMessage> {
    let arrow = if entry.reasoning_expanded {
        "▾"
    } else {
        "▸"
    };
    let status = if is_live && entry.message.content.is_empty() {
        "Thinking / Reasoning (streaming…)"
    } else {
        "Thinking / Reasoning"
    };
    let toggle = button(
        text!("{arrow} {status}")
            .size(12)
            .color(theme::TEXT_SECONDARY),
    )
    .padding([4, 8])
    .style(theme::subtle_button)
    .on_press(UiMessage::ToggleReasoning(entry.message.id.clone()));

    if entry.reasoning_expanded {
        column![
            toggle,
            container(
                text(reasoning)
                    .size(12.5)
                    .font(Font::MONOSPACE)
                    .color(theme::TEXT_SECONDARY),
            )
            .width(Fill)
            .padding(theme::SPACE_SM)
            .style(theme::reasoning_panel),
        ]
        .spacing(theme::SPACE_XS)
        .into()
    } else {
        toggle.into()
    }
}
