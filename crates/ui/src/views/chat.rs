use iced::font::{self, Font};
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Center, Element, Fill};
use yali_core::ExportFormat;

use crate::message::{ActiveView, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::chat_cards::{StudioMarkdownViewer, render_entry};
use crate::views::{engine_card, params_drawer};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let header = render_header(state);
    let feed: Element<'_, UiMessage> = if state.active_entries.is_empty() {
        render_empty_state(state)
    } else {
        let viewer = StudioMarkdownViewer {
            copied_code: state.last_copied_code.as_deref(),
        };
        let md_settings = theme::markdown_settings();
        let cards = state
            .active_entries
            .iter()
            .map(|entry| render_entry(state, entry, md_settings, &viewer));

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
    if state.studio.drawer_open {
        layout = layout.push(params_drawer::view(state));
    }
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
    let has_conv = state.active_conversation().is_some();
    let profile_label = state.selected_sampling_choice().to_string();

    let speed_badge = render_speed_badge(state);
    let drawer_btn = button(text!("⚙ {profile_label}").size(12))
        .padding([5, 10])
        .style(if state.studio.drawer_open {
            theme::primary_button
        } else {
            theme::subtle_button
        })
        .on_press(UiMessage::ToggleParamsDrawer);

    container(
        row![
            text(title)
                .size(15)
                .font(bold_font)
                .color(theme::TEXT_PRIMARY),
            space::horizontal(),
            speed_badge,
            drawer_btn,
            button(text("Export .md").size(11.5))
                .padding([5, 9])
                .style(theme::subtle_button)
                .on_press_maybe(
                    has_conv.then_some(UiMessage::ExportConversation(ExportFormat::Markdown))
                ),
            button(text("Export .json").size(11.5))
                .padding([5, 9])
                .style(theme::subtle_button)
                .on_press_maybe(
                    has_conv.then_some(UiMessage::ExportConversation(ExportFormat::Json))
                ),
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

fn render_speed_badge(state: &AppState) -> Element<'_, UiMessage> {
    match &state.active_stream {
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
        None => container(text("Idle").size(11))
            .padding([3, 8])
            .style(theme::pill_badge(theme::TEXT_MUTED))
            .into(),
    }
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
        "Type a prompt or attach code/images below. Enter sends · Shift+Enter inserts newline · Esc stops."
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
