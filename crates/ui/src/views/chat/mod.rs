mod card_parts;
mod cards;
mod composer;
mod conversations;
mod header;
mod header_pills;
mod inspector;
mod inspector_runtime;
mod inspector_vram;
pub(crate) mod markdown_view;
pub mod switcher;
mod switcher_preload;

use iced::widget::{button, column, container, opaque, row, scrollable, stack, text, tooltip};
use iced::{Alignment, Center, Element, Fill, Padding};
use yali_core::Role;

use crate::icons::{Icon, icon};
use crate::message::{ActiveView, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::chat::cards::render_entry;
use crate::views::engine_card;
use crate::views::widgets::{Tone, icon_label_button, with_tooltip, wrapped};

pub const CHAT_FEED_SCROLL_ID: &str = "chat-feed";
pub(crate) const FEED_MAX_WIDTH: f32 = 780.0;
const FEED_BOTTOM_PADDING: f32 = 48.0;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let center = container(
        column![feed_with_scroll_pill(state), composer::view(state)]
            .width(Fill)
            .height(Fill),
    )
    .width(Fill)
    .height(Fill)
    .clip(true)
    .style(theme::card);
    let mut workspace = row![].spacing(theme::SPACE_MD).height(Fill).width(Fill);
    if state.layout.conversations_open {
        workspace = workspace.push(conversations::view(state));
    }
    workspace = workspace.push(center);
    if state.layout.inspector_open {
        workspace = workspace.push(inspector::view(state));
    }
    column![header::view(state), workspace]
        .spacing(theme::SPACE_MD)
        .padding(theme::pad(
            theme::SPACE_MD,
            theme::SPACE_MD,
            theme::SPACE_MD,
            theme::SPACE_MD,
        ))
        .width(Fill)
        .height(Fill)
        .into()
}

fn feed_with_scroll_pill(state: &AppState) -> Element<'_, UiMessage> {
    let base = feed(state);
    if !state.layout.show_scroll_to_bottom || state.active_entries.is_empty() {
        return base;
    }
    let pill = opaque(with_tooltip(
        button(
            row![
                icon(Icon::ArrowDown, 13.0, theme::p().text),
                text("Latest")
                    .size(11.5)
                    .font(theme::SEMIBOLD)
                    .color(theme::p().text),
            ]
            .spacing(5)
            .align_y(Center),
        )
        .padding([5, 12])
        .style(theme::floating_scroll_pill)
        .on_press(UiMessage::ScrollChatToBottom),
        "Scroll to bottom",
        tooltip::Position::Top,
    ));
    let overlay = container(pill)
        .width(Fill)
        .height(Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::End)
        .padding(Padding {
            bottom: 10.0,
            ..Padding::ZERO
        });
    stack![base, overlay].width(Fill).height(Fill).into()
}

fn feed(state: &AppState) -> Element<'_, UiMessage> {
    if state.active_entries.is_empty() {
        return welcome(state);
    }
    let md_settings = theme::markdown_settings_scaled(state.settings.chat_font_scale.px());
    let live_id = state
        .active_stream
        .as_ref()
        .map(|s| &s.assistant_message_id);
    let last_completed_assistant = state
        .active_entries
        .iter()
        .rev()
        .find(|e| e.message.role == Role::Assistant && live_id != Some(&e.message.id))
        .map(|e| &e.message.id);
    let cards = state.active_entries.iter().map(|entry| {
        let is_last_asst = last_completed_assistant == Some(&entry.message.id);
        render_entry(state, entry, md_settings, is_last_asst)
    });

    let mut list_col = column(cards).spacing(theme::SPACE_MD).width(Fill);
    if !state.settings.expand_chat_full_width {
        list_col = list_col.max_width(FEED_MAX_WIDTH);
    }
    scrollable(container(list_col).center_x(Fill).padding(theme::pad(
        theme::SPACE_XL,
        theme::SPACE_LG,
        FEED_BOTTOM_PADDING,
        theme::SPACE_LG,
    )))
    .id(CHAT_FEED_SCROLL_ID)
    .on_scroll(|viewport| {
        let max_y = (viewport.content_bounds().height - viewport.bounds().height).max(0.0);
        let dist_from_bottom = (max_y - viewport.absolute_offset().y).max(0.0);
        let rel_y = viewport.relative_offset().y;
        UiMessage::ChatFeedScrolled {
            pinned_to_bottom: max_y <= 1.0 || dist_from_bottom <= 36.0,
            show_scroll_to_bottom: max_y > 24.0 && rel_y < 0.96,
        }
    })
    .width(Fill)
    .height(Fill)
    .style(theme::studio_scrollable)
    .into()
}

fn welcome(state: &AppState) -> Element<'_, UiMessage> {
    let hint = if state.models.is_empty() {
        "Download a GGUF model from Model Search, register a local file in Library, or connect Ollama / OpenAI in Settings."
    } else if state.active_model_id.is_none() {
        "Pick a model from the switcher above (Ctrl+L) to start chatting."
    } else if state.needs_local_engine_for_chat() {
        "A local GGUF model is selected, but llama-server is not installed yet."
    } else {
        "Enter sends · Shift+Enter adds a new line · Esc stops generation."
    };

    let mut content = column![
        icon(Icon::Sparkles, 26.0, theme::p().accent),
        text("Start a conversation")
            .size(20)
            .font(theme::SEMIBOLD)
            .color(theme::p().text),
        wrapped(hint)
            .size(13)
            .color(theme::p().text_secondary)
            .align_x(Center),
        welcome_actions(state),
    ]
    .spacing(theme::SPACE_MD)
    .align_x(Center)
    .max_width(520);

    if state.needs_local_engine_for_chat()
        && let Some(card) = engine_card::contextual_install_card(state)
    {
        content = content.push(container(card).padding([theme::SPACE_MD, 0.0]));
    }

    container(content)
        .width(Fill)
        .height(Fill)
        .center(Fill)
        .into()
}

fn welcome_actions(state: &AppState) -> Element<'_, UiMessage> {
    let mut actions = row![].spacing(theme::SPACE_SM);
    if state.models.is_empty() {
        actions = actions
            .push(icon_label_button(
                Icon::Search,
                "Browse models",
                Tone::Primary,
                Some(UiMessage::SwitchView(ActiveView::ModelSearch)),
            ))
            .push(icon_label_button(
                Icon::Folder,
                "Add local GGUF",
                Tone::Subtle,
                Some(UiMessage::SwitchView(ActiveView::Library)),
            ));
    } else if let Some(model) = state.reloadable_model() {
        actions = actions.push(icon_label_button(
            Icon::Refresh,
            format!("Reload {}", model.display_name),
            Tone::Primary,
            Some(UiMessage::ReloadLastModel),
        ));
    }
    actions.into()
}
