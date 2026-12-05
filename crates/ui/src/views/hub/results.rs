use iced::font::{self, Font};
use iced::widget::{button, column, container, row, scrollable, space, text, text_input};
use iced::{Center, Element, Fill, FillPortion};
use yali_core::HubModelSummary;

use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::hub::{capability_meta, format_compact_count, format_relative_age};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let search_bar = render_search_bar(state);
    let visible = state.hub.visible_results(state.hardware.as_ref());
    let status_line = render_status_line(state, visible.len());

    let list_body: Element<'_, UiMessage> = if state.hub.search_loading && visible.is_empty() {
        container(
            text("Searching Hugging Face GGUF repositories…")
                .size(13)
                .color(theme::TEXT_MUTED),
        )
        .width(Fill)
        .height(Fill)
        .padding(theme::SPACE_LG)
        .into()
    } else if visible.is_empty() {
        container(
            text("No matching GGUF repositories found. Try adjusting your search or device fit filter.")
                .size(13)
                .color(theme::TEXT_MUTED),
        )
        .width(Fill)
        .height(Fill)
        .padding(theme::SPACE_LG)
        .into()
    } else {
        let selected_id = state.hub.selected_repo_id.as_deref();
        let cards = visible.into_iter().map(|summary| {
            render_model_card(summary, selected_id == Some(summary.repo_id.as_str()))
        });
        scrollable(
            column(cards)
                .spacing(theme::SPACE_SM)
                .padding([theme::SPACE_SM, theme::SPACE_MD])
                .width(Fill),
        )
        .width(Fill)
        .height(Fill)
        .style(theme::studio_scrollable)
        .into()
    };

    column![search_bar, status_line, list_body]
        .width(FillPortion(5))
        .height(Fill)
        .into()
}

fn render_search_bar(state: &AppState) -> Element<'_, UiMessage> {
    let input = text_input(
        "Search Hugging Face GGUF models by name or author...",
        &state.hub.search_query,
    )
    .on_input(UiMessage::HubSearchQueryChanged)
    .on_submit(UiMessage::HubSearchSubmit)
    .size(13.5)
    .padding([8, 12])
    .style(theme::studio_text_input);

    let search_btn = button(
        text(if state.hub.search_loading {
            "…"
        } else {
            "Search"
        })
        .size(12.5),
    )
    .padding([8, 12])
    .style(theme::primary_button)
    .on_press(UiMessage::HubSearchSubmit);

    container(
        row![input, search_btn]
            .spacing(theme::SPACE_SM)
            .align_y(Center),
    )
    .width(Fill)
    .padding([10, 12])
    .style(theme::header_bar)
    .into()
}

fn render_status_line(state: &AppState, count: usize) -> Element<'_, UiMessage> {
    let heading = if state.hub.search_query.trim().is_empty() {
        format!("Curated Top GGUF Models ({count})")
    } else {
        format!(
            "Results for \"{}\" ({count})",
            state.hub.search_query.trim()
        )
    };
    let right = if state.hub.search_loading {
        "Updating…"
    } else {
        "GGUF · Hugging Face"
    };
    container(
        row![
            text(heading).size(12).color(theme::TEXT_SECONDARY),
            space::horizontal(),
            text(right).size(11).color(theme::TEXT_MUTED),
        ]
        .align_y(Center),
    )
    .width(Fill)
    .padding([6, 12])
    .into()
}

fn render_model_card(summary: &HubModelSummary, is_selected: bool) -> Element<'_, UiMessage> {
    let semibold = Font {
        weight: font::Weight::Semibold,
        ..Font::default()
    };

    let mut top_row = row![
        text(&summary.display_name)
            .size(13.5)
            .font(semibold)
            .color(theme::TEXT_PRIMARY),
        space::horizontal(),
    ]
    .spacing(theme::SPACE_XS)
    .align_y(Center);

    if let Some(params) = &summary.parameter_label {
        top_row = top_row.push(
            container(text(params).size(10.5))
                .padding([2, 6])
                .style(theme::pill_badge(theme::ACCENT)),
        );
    }

    let badges_row = render_author_and_badges(summary);
    let stats_row = row![
        text!("↓ {}", format_compact_count(summary.downloads))
            .size(11.5)
            .color(theme::TEXT_MUTED),
        text!("♥ {}", format_compact_count(summary.likes))
            .size(11.5)
            .color(theme::TEXT_MUTED),
        space::horizontal(),
        text(format_relative_age(summary.updated_at.as_deref()))
            .size(11)
            .color(theme::TEXT_MUTED),
    ]
    .spacing(theme::SPACE_MD)
    .align_y(Center);

    button(
        column![top_row, badges_row, stats_row]
            .spacing(5)
            .width(Fill),
    )
    .width(Fill)
    .padding([10, 12])
    .style(theme::conversation_row_button(is_selected))
    .on_press(UiMessage::HubSelectModel(summary.repo_id.clone()))
    .into()
}

fn render_author_and_badges(summary: &HubModelSummary) -> Element<'_, UiMessage> {
    let mut badges_row = row![
        text(&summary.author)
            .size(11.5)
            .color(theme::TEXT_SECONDARY)
    ]
    .spacing(6)
    .align_y(Center);
    for &cap in &summary.capabilities {
        let (label, tint) = capability_meta(cap);
        badges_row = badges_row.push(
            container(text(label).size(10))
                .padding([1, 6])
                .style(theme::pill_badge(tint)),
        );
    }
    badges_row.into()
}
