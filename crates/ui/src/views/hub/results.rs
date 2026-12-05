use iced::widget::{button, column, container, row, scrollable, space, text, text_input};
use iced::{Center, Element, Fill, Font};
use yali_core::HubModelSummary;

use crate::icons::{Icon, icon};
use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::hub::{capability_meta, format_compact_count, format_relative_age};
use crate::views::widgets::{HEADER_HEIGHT, empty_state, hairline_h, icon_tag, truncate};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let visible = state.hub.visible_results(state.hardware.as_ref());
    let status_line = status_line(state, visible.len());

    let list_body: Element<'_, UiMessage> = if state.hub.search_loading && visible.is_empty() {
        empty_state(
            Icon::Search,
            "Searching Hugging Face",
            "Fetching GGUF repositories…",
        )
    } else if visible.is_empty() {
        empty_state(
            Icon::Search,
            "No matching models",
            "Try a different query or relax the device-fit and capability filters.",
        )
    } else {
        let selected_id = state.hub.selected_repo_id.as_deref();
        let rows = visible
            .into_iter()
            .map(|summary| result_row(summary, selected_id == Some(summary.repo_id.as_str())));
        scrollable(
            column(rows)
                .spacing(2)
                .padding([theme::SPACE_XS, theme::SPACE_MD])
                .width(Fill),
        )
        .height(Fill)
        .style(theme::studio_scrollable)
        .into()
    };

    column![search_bar(state), hairline_h(), status_line, list_body]
        .width(Fill)
        .height(Fill)
        .into()
}

fn search_bar(state: &AppState) -> Element<'_, UiMessage> {
    let input = text_input("Search Hugging Face GGUF models…", &state.hub.search_query)
        .on_input(UiMessage::HubSearchQueryChanged)
        .on_submit(UiMessage::HubSearchSubmit)
        .size(13)
        .padding([7, 10])
        .style(theme::studio_text_input);

    container(
        row![icon(Icon::Search, theme::ICON_MD, theme::TEXT_MUTED), input]
            .spacing(theme::SPACE_SM)
            .align_y(Center),
    )
    .width(Fill)
    .height(HEADER_HEIGHT)
    .padding([0.0, theme::SPACE_LG])
    .center_y(HEADER_HEIGHT)
    .into()
}

fn status_line(state: &AppState, count: usize) -> Element<'_, UiMessage> {
    let heading = if state.hub.search_query.trim().is_empty() {
        format!("Trending GGUF models · {count}")
    } else {
        format!(
            "Results for \"{}\" · {count}",
            state.hub.search_query.trim()
        )
    };
    let right = if state.hub.search_loading {
        "Updating…"
    } else {
        "huggingface.co"
    };
    container(
        row![
            text(heading).size(11.5).color(theme::TEXT_MUTED),
            space::horizontal(),
            text(right).size(11).color(theme::TEXT_MUTED),
        ]
        .align_y(Center),
    )
    .width(Fill)
    .padding([10.0, theme::SPACE_LG + theme::SPACE_XS])
    .into()
}

fn result_row(summary: &HubModelSummary, is_selected: bool) -> Element<'_, UiMessage> {
    let mut title = row![
        text(truncate(&summary.display_name, 44))
            .size(13.5)
            .font(theme::SEMIBOLD)
            .color(theme::TEXT_PRIMARY),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);
    if let Some(params) = &summary.parameter_label {
        title = title.push(
            container(text(params).size(10.5).font(Font::MONOSPACE))
                .padding([1, 6])
                .style(theme::neutral_pill),
        );
    }

    let mut meta = row![
        text(&summary.author)
            .size(11.5)
            .color(theme::TEXT_SECONDARY)
    ]
    .spacing(6)
    .align_y(Center);
    for &cap in &summary.capabilities {
        let (label, kind) = capability_meta(cap);
        meta = meta.push(icon_tag(kind, label, theme::TEXT_SECONDARY));
    }

    let stats = row![
        icon(Icon::Download, 12.0, theme::TEXT_MUTED),
        text(format_compact_count(summary.downloads))
            .size(11)
            .color(theme::TEXT_MUTED),
        icon(Icon::Heart, 12.0, theme::TEXT_MUTED),
        text(format_compact_count(summary.likes))
            .size(11)
            .color(theme::TEXT_MUTED),
        space::horizontal(),
        text(format_relative_age(summary.updated_at.as_deref()))
            .size(11)
            .color(theme::TEXT_MUTED),
    ]
    .spacing(5)
    .align_y(Center);

    button(column![title, meta, stats].spacing(6).width(Fill))
        .width(Fill)
        .padding([10, 12])
        .style(theme::list_item_button(is_selected))
        .on_press(UiMessage::HubSelectModel(summary.repo_id.clone()))
        .into()
}
