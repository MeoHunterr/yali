use iced::font::{self, Font};
use iced::widget::{button, column, container, markdown, row, scrollable, space, text};
use iced::{Center, Element, Fill};
use yali_core::Role;

use crate::message::{ActiveView, UiMessage};
use crate::state::{ActiveStream, AppState, MessageEntry};
use crate::theme;
use crate::views::engine_card;

struct StudioMarkdownViewer<'a> {
    copied_code: Option<&'a str>,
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

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let header = render_header(state);
    let feed: Element<'_, UiMessage> = if state.active_entries.is_empty() {
        render_empty_state(state)
    } else {
        let viewer = StudioMarkdownViewer {
            copied_code: state.last_copied_code.as_deref(),
        };
        let md_settings = theme::markdown_settings();
        let active_stream = state.active_stream.as_ref();
        let cards = state
            .active_entries
            .iter()
            .map(|entry| render_entry(entry, active_stream, md_settings, &viewer));

        scrollable(
            column(cards)
                .spacing(theme::SPACE_MD)
                .padding(theme::SPACE_LG)
                .width(Fill),
        )
        .width(Fill)
        .height(Fill)
        .anchor_bottom()
        .style(theme::studio_scrollable)
        .into()
    };

    let mut layout = column![header].width(Fill).height(Fill);
    if let Some(onboarding) = engine_card::onboarding_banner(state) {
        layout = layout.push(onboarding);
    }
    if let Some(banner) = render_banner(state) {
        layout = layout.push(banner);
    }
    layout.push(feed).into()
}

fn render_header(state: &AppState) -> Element<'_, UiMessage> {
    let bold_font = Font {
        weight: font::Weight::Semibold,
        ..Font::default()
    };
    let title = state
        .active_conversation()
        .map_or("New Chat", |c| c.title.as_str());

    let speed_badge: Element<'_, UiMessage> = match &state.active_stream {
        Some(stream) => container(
            text!(
                "⚡ {:.1} tok/s · {} tok",
                stream.live_tps,
                stream.delta_chunks
            )
            .size(12),
        )
        .padding([3, 10])
        .style(theme::pill_badge(theme::ACCENT))
        .into(),
        None => container(text("Idle · 0% CPU").size(11))
            .padding([3, 8])
            .style(theme::pill_badge(theme::TEXT_MUTED))
            .into(),
    };

    container(
        row![
            text(title)
                .size(15)
                .font(bold_font)
                .color(theme::TEXT_PRIMARY),
            space::horizontal(),
            speed_badge,
            button(text("Model Search").size(12))
                .padding([5, 10])
                .style(theme::subtle_button)
                .on_press(UiMessage::SwitchView(ActiveView::ModelSearch)),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
    )
    .width(Fill)
    .padding([10, 16])
    .style(theme::header_bar)
    .into()
}

fn render_banner(state: &AppState) -> Option<Element<'_, UiMessage>> {
    let (msg, is_err) = if let Some(err) = &state.error_banner {
        (err.as_str(), true)
    } else if let Some(note) = &state.status_notice {
        (note.as_str(), false)
    } else {
        return None;
    };

    let banner = container(
        row![
            text(msg).size(12).color(if is_err {
                theme::TEXT_PRIMARY
            } else {
                theme::SUCCESS
            }),
            space::horizontal(),
            button(text("Dismiss").size(11))
                .padding([3, 8])
                .style(theme::ghost_button)
                .on_press(UiMessage::DismissBanner),
        ]
        .align_y(Center),
    )
    .width(Fill)
    .padding([8, 14]);

    if is_err {
        Some(banner.style(theme::error_banner_box).into())
    } else {
        Some(banner.style(theme::surface_card).into())
    }
}

fn render_empty_state(state: &AppState) -> Element<'_, UiMessage> {
    let hint = if state.models.is_empty() {
        "Open Models & Settings to register a local .gguf weight file or connect Ollama / OpenAI."
    } else {
        "Type a prompt below. Enter sends · Shift+Enter inserts newline · Esc stops generation."
    };
    container(
        column![
            text("Native GPU-Rendered Local AI Studio")
                .size(18)
                .color(theme::TEXT_PRIMARY),
            text(hint).size(13).color(theme::TEXT_SECONDARY),
        ]
        .spacing(theme::SPACE_SM)
        .align_x(Center),
    )
    .width(Fill)
    .height(Fill)
    .center(Fill)
    .into()
}

fn render_entry<'a>(
    entry: &'a MessageEntry,
    active_stream: Option<&ActiveStream>,
    md_settings: markdown::Settings,
    viewer: &StudioMarkdownViewer<'a>,
) -> Element<'a, UiMessage> {
    match entry.message.role {
        Role::User => container(
            column![
                text("You").size(11).color(theme::ACCENT),
                text(&entry.message.content)
                    .size(14.5)
                    .color(theme::TEXT_PRIMARY),
            ]
            .spacing(4),
        )
        .width(Fill)
        .padding(theme::SPACE_MD)
        .style(theme::user_bubble)
        .into(),
        Role::System => container(
            text!("System: {}", entry.message.content)
                .size(12)
                .color(theme::TEXT_MUTED),
        )
        .width(Fill)
        .padding([6, 12])
        .style(theme::reasoning_panel)
        .into(),
        Role::Assistant => render_assistant_card(entry, active_stream, md_settings, viewer),
    }
}

fn render_assistant_card<'a>(
    entry: &'a MessageEntry,
    active_stream: Option<&ActiveStream>,
    md_settings: markdown::Settings,
    viewer: &StudioMarkdownViewer<'a>,
) -> Element<'a, UiMessage> {
    let is_live = active_stream.is_some_and(|s| s.assistant_message_id == entry.message.id);
    let mut items: Vec<Element<'a, UiMessage>> =
        vec![render_assistant_header(entry, active_stream, is_live)];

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

    let mut top_row = row![
        text("Assistant").size(11).color(theme::TEXT_SECONDARY),
        space::horizontal()
    ]
    .align_y(Center);
    if let Some((label, tint)) = badge_text {
        top_row = top_row.push(
            container(text(label).size(11))
                .padding([2, 8])
                .style(theme::pill_badge(tint)),
        );
    }
    top_row.into()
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
