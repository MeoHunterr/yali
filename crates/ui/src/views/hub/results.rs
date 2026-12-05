use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Center, Element, Fill, Font};
use yali_core::HubModelSummary;

use crate::icons::{Icon, icon};
use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::hub::{capability_meta, format_compact_count, format_relative_age};
use crate::views::widgets::{card_sized, count_pill, empty_state, icon_tag, wrapped};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let visible = state.hub.visible_results(state.hardware.as_ref());
    let heading = if state.hub.search_query.trim().is_empty() {
        format!("Trending · {}", visible.len())
    } else {
        format!("{} results", visible.len())
    };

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
        scrollable(column(rows).spacing(4).width(Fill))
            .height(Fill)
            .style(theme::studio_scrollable)
            .into()
    };
    card_sized("Models", Some(count_pill(heading)), list_body, Fill)
}

fn result_row(summary: &HubModelSummary, is_selected: bool) -> Element<'_, UiMessage> {
    let pal = theme::p();
    let mut title = row![
        container(
            wrapped(&summary.display_name)
                .size(13.5)
                .font(theme::SEMIBOLD)
                .color(pal.text)
        )
        .width(Fill)
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);
    if let Some(params) = &summary.parameter_label {
        title = title.push(
            container(text(params).size(10.5).font(Font::MONOSPACE))
                .padding([1, 8])
                .style(theme::neutral_pill),
        );
    }

    let mut meta = row![
        wrapped(&summary.author)
            .size(11.5)
            .color(pal.text_secondary)
    ]
    .spacing(6)
    .align_y(Center);
    for &cap in &summary.capabilities {
        let (label, kind) = capability_meta(cap);
        meta = meta.push(icon_tag(kind, label, pal.text_secondary));
    }

    let stats = row![
        icon(Icon::Download, 12.0, pal.text_muted),
        text(format_compact_count(summary.downloads))
            .size(11)
            .color(pal.text_muted),
        icon(Icon::Heart, 12.0, pal.text_muted),
        text(format_compact_count(summary.likes))
            .size(11)
            .color(pal.text_muted),
        space::horizontal(),
        text(format_relative_age(summary.updated_at.as_deref()))
            .size(11)
            .color(pal.text_muted),
    ]
    .spacing(5)
    .align_y(Center);

    button(column![title, meta.wrap(), stats].spacing(6).width(Fill))
        .width(Fill)
        .padding([10, 12])
        .style(theme::list_item_button(is_selected))
        .on_press(UiMessage::HubSelectModel(summary.repo_id.clone()))
        .into()
}
