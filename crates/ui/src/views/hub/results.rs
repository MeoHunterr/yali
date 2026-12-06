use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Center, Element, Fill, Font};
use yali_core::{HardwareProfile, HubModelSummary};

use crate::hub_state::COLLAPSED_RECOMMENDATION_COUNT;
use crate::icons::{Icon, brand_badge, icon, verified_badge};
use crate::message::{UiMessage, format_bytes_gib};
use crate::state::AppState;
use crate::theme;
use crate::views::hub::{capability_meta, format_compact_count, format_relative_age};
use crate::views::widgets::{
    Tone, card_sized, count_pill, empty_state, hairline_h, icon_tag, single_line, split_row,
    text_button, wrapped,
};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let visible = state.hub.visible_results(state.hardware.as_ref());
    let is_browse = state.hub.search_query.trim().is_empty();
    let total = visible.len();
    let heading = if is_browse {
        format!("Live · {total} models")
    } else if total == 1 {
        "1 result".to_owned()
    } else {
        format!("{total} results")
    };

    let list_body: Element<'_, UiMessage> = if state.hub.search_loading && visible.is_empty() {
        empty_state(
            Icon::Search,
            "Searching Hugging Face",
            "Fetching live GGUF repositories…",
        )
    } else if visible.is_empty() {
        empty_state(
            Icon::Search,
            "No matching models",
            "Try a different query or relax the device-fit and capability filters.",
        )
    } else if is_browse {
        render_browse_sections(state)
    } else {
        render_query_sections(state, visible)
    };
    card_sized("Models", Some(count_pill(heading)), list_body, Fill)
}

fn render_browse_sections(state: &AppState) -> Element<'_, UiMessage> {
    let selected_id = state.hub.selected_repo_id.as_deref();
    let (recommended, total_rec, community_and_all) =
        state.hub.grouped_browse_results(state.hardware.as_ref());

    let mut content = column![].spacing(theme::SPACE_MD).width(Fill);
    if !recommended.is_empty() {
        let header = build_recommended_header(
            state.hardware.as_ref(),
            total_rec,
            state.hub.recommendations_expanded,
        );
        let rec_rows = recommended
            .into_iter()
            .map(|summary| result_row(summary, selected_id == Some(summary.repo_id.as_str())));
        content = content.push(
            column![header, column(rec_rows).spacing(4).width(Fill)]
                .spacing(6)
                .width(Fill),
        );
    }

    if !community_and_all.is_empty() {
        if total_rec > 0 {
            content = content.push(hairline_h());
        }
        let all_count = community_and_all.len();
        let all_rows = community_and_all
            .into_iter()
            .map(|summary| result_row(summary, selected_id == Some(summary.repo_id.as_str())));
        content = content.push(
            column![
                text!("COMMUNITY & ALL RESULTS ({all_count})")
                    .size(11)
                    .font(theme::SEMIBOLD)
                    .color(theme::p().text_muted),
                column(all_rows).spacing(4).width(Fill),
            ]
            .spacing(6)
            .width(Fill),
        );
    }

    scrollable(content)
        .height(Fill)
        .style(theme::studio_scrollable)
        .into()
}

fn build_recommended_header(
    hardware: Option<&HardwareProfile>,
    total_rec: usize,
    expanded: bool,
) -> Element<'static, UiMessage> {
    let hw_tag = match hardware {
        Some(hw) if !hw.gpus.is_empty() => format_bytes_gib(hw.total_vram_bytes()),
        Some(hw) => format!("CPU · {}", format_bytes_gib(hw.available_system_ram_bytes)),
        None => "Auto-fit".to_owned(),
    };
    let left = row![
        icon(Icon::Sparkles, 13.0, theme::p().accent),
        text("RECOMMENDED FOR YOUR HARDWARE")
            .size(11)
            .font(theme::SEMIBOLD)
            .color(theme::p().text_secondary),
        single_line(format!("· {hw_tag}"))
            .size(11)
            .color(theme::p().text_muted),
    ]
    .spacing(5)
    .align_y(Center);

    if total_rec > COLLAPSED_RECOMMENDATION_COUNT {
        let toggle_label = if expanded {
            "Show less".to_owned()
        } else {
            format!("Show more ({total_rec})")
        };
        split_row(
            left,
            text_button(
                toggle_label,
                Tone::Ghost,
                Some(UiMessage::HubToggleRecommendationsExpanded),
            ),
        )
    } else {
        left.into()
    }
}

fn render_query_sections<'a>(
    state: &'a AppState,
    visible: Vec<&'a HubModelSummary>,
) -> Element<'a, UiMessage> {
    let selected_id = state.hub.selected_repo_id.as_deref();
    let (verified, community): (Vec<&HubModelSummary>, Vec<&HubModelSummary>) =
        visible.into_iter().partition(|s| s.is_verified);

    let mut content = column![].spacing(theme::SPACE_MD).width(Fill);
    if !verified.is_empty() {
        let rows = verified
            .iter()
            .map(|summary| result_row(summary, selected_id == Some(summary.repo_id.as_str())));
        content = content.push(
            column![
                text!("VERIFIED & OFFICIAL ({})", verified.len())
                    .size(11)
                    .font(theme::SEMIBOLD)
                    .color(theme::p().text_muted),
                column(rows).spacing(4).width(Fill),
            ]
            .spacing(6)
            .width(Fill),
        );
    }
    if !community.is_empty() {
        if !verified.is_empty() {
            content = content.push(hairline_h());
        }
        let rows = community
            .iter()
            .map(|summary| result_row(summary, selected_id == Some(summary.repo_id.as_str())));
        content = content.push(
            column![
                text!("COMMUNITY & ALL RESULTS ({})", community.len())
                    .size(11)
                    .font(theme::SEMIBOLD)
                    .color(theme::p().text_muted),
                column(rows).spacing(4).width(Fill),
            ]
            .spacing(6)
            .width(Fill),
        );
    }

    scrollable(content)
        .height(Fill)
        .style(theme::studio_scrollable)
        .into()
}

fn result_row(summary: &HubModelSummary, is_selected: bool) -> Element<'_, UiMessage> {
    let pal = theme::p();
    let title = result_title_row(summary);

    let mut author_group = row![
        wrapped(&summary.author)
            .size(11.5)
            .color(pal.text_secondary)
    ]
    .spacing(4)
    .align_y(Center);
    if summary.is_verified {
        author_group = author_group.push(verified_badge(11.5));
    }

    let mut meta = row![author_group].spacing(6).align_y(Center);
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

fn result_title_row(summary: &HubModelSummary) -> Element<'_, UiMessage> {
    let mut name_row = row![
        wrapped(&summary.display_name)
            .size(13.5)
            .font(theme::SEMIBOLD)
            .color(theme::p().text),
    ]
    .spacing(5)
    .align_y(Center);
    if summary.is_verified {
        name_row = name_row.push(verified_badge(14.0));
    }

    let mut title = row![
        brand_badge(summary.brand_kind, 22.0),
        container(name_row).width(Fill),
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
    title.into()
}
