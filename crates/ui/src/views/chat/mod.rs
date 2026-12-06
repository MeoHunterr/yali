mod cards;
mod composer;
mod conversations;
mod header;
mod inspector;
mod switcher;

use iced::widget::{column, container, row, scrollable, stack, text};
use iced::{Center, Element, Fill};

use crate::icons::{Icon, icon};
use crate::message::{ActiveView, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::chat::cards::{StudioMarkdownViewer, render_entry};
use crate::views::engine_card;
use crate::views::widgets::{Tone, icon_label_button, wrapped};

pub const CHAT_FEED_SCROLL_ID: &str = "chat-feed";
pub(crate) const FEED_MAX_WIDTH: f32 = 780.0;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let center = container(
        column![feed(state), composer::view(state)]
            .width(Fill)
            .height(Fill),
    )
    .width(Fill)
    .height(Fill)
    .style(theme::card);
    let mut workspace = row![].spacing(theme::GRID_GAP).height(Fill);
    if state.layout.conversations_open {
        workspace = workspace.push(conversations::view(state));
    }
    workspace = workspace.push(center);
    if state.layout.inspector_open {
        workspace = workspace.push(inspector::view(state));
    }
    let base = column![header::view(state), workspace]
        .spacing(theme::SPACE_MD)
        .padding(theme::pad(
            theme::SPACE_MD,
            theme::SPACE_XL,
            theme::SPACE_LG,
            theme::SPACE_XL,
        ))
        .width(Fill)
        .height(Fill);

    if state.layout.model_switcher_open {
        stack![base, switcher::backdrop(), switcher::view(state)]
            .width(Fill)
            .height(Fill)
            .into()
    } else {
        base.into()
    }
}

fn feed(state: &AppState) -> Element<'_, UiMessage> {
    if state.active_entries.is_empty() {
        return welcome(state);
    }
    let viewer = StudioMarkdownViewer {
        copied_code: state.last_copied_code.as_deref(),
    };
    let md_settings = theme::markdown_settings();
    let cards = state
        .active_entries
        .iter()
        .map(|entry| render_entry(state, entry, md_settings, &viewer));

    scrollable(
        container(
            column(cards)
                .spacing(theme::SPACE_LG)
                .max_width(FEED_MAX_WIDTH)
                .width(Fill),
        )
        .center_x(Fill)
        .padding([theme::SPACE_XL, theme::SPACE_XL]),
    )
    .id(CHAT_FEED_SCROLL_ID)
    .on_scroll(|viewport| {
        let max_y = (viewport.content_bounds().height - viewport.bounds().height).max(0.0);
        let dist_from_bottom = (max_y - viewport.absolute_offset().y).max(0.0);
        UiMessage::ChatFeedScrolled {
            pinned_to_bottom: max_y <= 1.0 || dist_from_bottom <= 36.0,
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
