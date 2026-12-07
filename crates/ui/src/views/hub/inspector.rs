use iced::widget::{
    button, column, container, markdown, progress_bar, row, scrollable, text, tooltip,
};
use iced::{Center, Element, Fill, Font};
use yali_core::{DownloadState, HubModelDetails, QuantOption};
use yali_hub::RecommendedQuant;

use crate::icons::{Icon, brand_badge, icon, verified_badge};
use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::hub::{fit_verdict_style, format_compact_count, format_size_gb};
use crate::views::widgets::{
    Tone, card_sized, elide_middle, empty_state, hairline_h, icon_button, icon_label_button,
    section_label, single_line, split_row, status_pill, tag, with_tooltip, wrapped,
};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    card_sized("Model Inspector", None, inspector_body(state), Fill)
}

fn inspector_body(state: &AppState) -> Element<'_, UiMessage> {
    if state.hub.details_loading && state.hub.selected_details.is_none() {
        return empty_state(
            Icon::Download,
            "Loading repository",
            "Fetching quantization options and the model card…",
        );
    }
    let Some(details) = &state.hub.selected_details else {
        return container(empty_state(
            Icon::Library,
            "Select a model",
            "Compare quantizations, check VRAM fit, and read the model card.",
        ))
        .height(Fill)
        .center_y(Fill)
        .into();
    };
    scrollable(
        column![
            inspector_header(state, details),
            quant_options(state, details),
            hairline_h(),
            readme_section(state),
        ]
        .spacing(theme::SPACE_LG)
        .padding(theme::pad(0.0, theme::SPACE_MD, 0.0, 0.0))
        .width(Fill),
    )
    .height(Fill)
    .style(theme::studio_scrollable)
    .into()
}

fn inspector_header<'a>(
    state: &'a AppState,
    details: &'a HubModelDetails,
) -> Element<'a, UiMessage> {
    let repo_id = &details.summary.repo_id;
    let copied = state.hub.copied_repo_id.as_deref() == Some(repo_id.as_str());
    let status = if state.hub.details_loading {
        "Refreshing…"
    } else {
        ""
    };
    let mut heading_left = row![
        brand_badge(details.summary.brand_kind, 24.0),
        wrapped(repo_id)
            .size(15)
            .font(theme::SEMIBOLD)
            .color(theme::p().text),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);
    if details.summary.is_verified {
        heading_left = heading_left.push(verified_badge(15.0));
    }
    let title_row = split_row(
        heading_left,
        row![
            single_line(status).size(11).color(theme::p().text_muted),
            icon_button(
                if copied { Icon::Check } else { Icon::Copy },
                if copied { "Copied" } else { "Copy repo ID" },
                Some(UiMessage::HubCopyRepoId(repo_id.clone())),
            ),
        ]
        .spacing(theme::SPACE_XS)
        .align_y(Center),
    );
    column![title_row, inspector_pills(details)]
        .spacing(theme::SPACE_SM)
        .into()
}

fn inspector_pills(details: &HubModelDetails) -> Element<'_, UiMessage> {
    let mut pills = row![
        text!(
            "{} downloads · {} likes",
            format_compact_count(details.summary.downloads),
            format_compact_count(details.summary.likes)
        )
        .size(12)
        .color(theme::p().text_secondary),
    ]
    .spacing(6)
    .align_y(Center);
    if let Some(params) = &details.summary.parameter_label {
        pills = pills.push(tag(format!("{params} params"), theme::p().text_secondary));
    }
    if let Some(arch) = &details.summary.architecture {
        pills = pills.push(tag(arch.as_str(), theme::p().text_secondary));
    }
    if let Some(ctx) = details.context_length {
        let label = if ctx >= 1024 {
            format!("{}K ctx", ctx / 1024)
        } else {
            format!("{ctx} ctx")
        };
        pills = pills.push(tag(label, theme::p().text_secondary));
    }
    pills.wrap().into()
}

fn quant_options<'a>(state: &'a AppState, details: &'a HubModelDetails) -> Element<'a, UiMessage> {
    if details.quant_options.is_empty() {
        return text("No downloadable GGUF files were found in this repository.")
            .size(12.5)
            .color(theme::p().text_muted)
            .into();
    }
    let selected_label = state.hub.selected_quant().map(|q| q.quant_label.as_str());
    let rows = details.quant_options.iter().map(|opt| {
        quant_row(
            state,
            &details.summary.repo_id,
            opt,
            selected_label == Some(opt.quant_label.as_str()),
        )
    });
    let mut section = column![section_label("DOWNLOAD OPTIONS")].spacing(theme::SPACE_SM);
    if let Some(rec) = state.hub.recommended_quant.as_ref() {
        section = section.push(recommended_hero_card(state, details, rec));
    }
    let all_label = text(format!(
        "ALL QUANTIZATIONS ({})",
        details.quant_options.len()
    ))
    .size(11)
    .font(theme::SEMIBOLD)
    .color(theme::p().text_muted);
    section
        .push(all_label)
        .push(column(rows).spacing(2).width(Fill))
        .into()
}

fn recommended_hero_card<'a>(
    state: &'a AppState,
    details: &'a HubModelDetails,
    rec: &'a RecommendedQuant,
) -> Element<'a, UiMessage> {
    let fit = fit_verdict_style(rec.fit_verdict);
    let heading = match rec.gpu_name.as_deref() {
        Some(gpu) if !gpu.trim().is_empty() => format!("Recommended for your GPU ({gpu})"),
        _ => "Recommended for your system".to_owned(),
    };
    let title_row = split_row(
        row![
            icon(Icon::Sparkles, 14.0, theme::p().accent),
            wrapped(heading)
                .size(12.5)
                .font(theme::SEMIBOLD)
                .color(theme::p().text),
        ]
        .spacing(6)
        .align_y(Center),
        status_pill(rec.fit_badge.as_str(), fit.tint),
    );
    let matched_opt = details
        .quant_options
        .iter()
        .find(|q| q.quant_label == rec.quant_label);
    let cta = quant_action(state, &details.summary.repo_id, &rec.quant_label, true);
    container(
        column![
            title_row,
            split_row(recommended_meta_row(rec, matched_opt), cta),
            wrapped(&rec.reason)
                .size(12)
                .color(theme::p().text_secondary),
        ]
        .spacing(theme::SPACE_SM),
    )
    .width(Fill)
    .padding(theme::SPACE_MD)
    .style(theme::active_row)
    .into()
}

fn elided_quant_label<'a>(label: &'a str, max_chars: usize, size: f32) -> Element<'a, UiMessage> {
    let shown = elide_middle(label, max_chars);
    let text_el = single_line(shown)
        .size(size)
        .font(Font::MONOSPACE)
        .color(theme::p().text);
    if label.chars().count() > max_chars {
        with_tooltip(text_el, label, tooltip::Position::Top)
    } else {
        text_el.into()
    }
}

fn recommended_meta_row<'a>(
    rec: &'a RecommendedQuant,
    matched_opt: Option<&'a QuantOption>,
) -> Element<'a, UiMessage> {
    let mut meta = row![
        elided_quant_label(&rec.quant_label, 28, 14.0),
        single_line(format_size_gb(rec.total_bytes))
            .size(12)
            .color(theme::p().text_secondary),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);
    if let Some(opt) = matched_opt {
        if opt.primary_and_shard_files.len() > 1 {
            meta = meta.push(tag(
                format!("{} shards", opt.primary_and_shard_files.len()),
                theme::p().text_muted,
            ));
        }
        if opt.mmproj_file.is_some() {
            meta = meta.push(tag("mmproj", theme::p().text_secondary));
        }
    }
    meta.wrap().into()
}

fn quant_row<'a>(
    state: &'a AppState,
    repo_id: &'a str,
    opt: &'a QuantOption,
    is_selected: bool,
) -> Element<'a, UiMessage> {
    let fit = fit_verdict_style(opt.fit_verdict);
    let mut info = row![
        elided_quant_label(&opt.quant_label, 30, 12.5),
        single_line(format_size_gb(opt.total_bytes))
            .size(11.5)
            .color(theme::p().text_secondary),
        progress_bar(0.0..=1.0, fit.bar_level)
            .length(42)
            .girth(3)
            .style(theme::studio_progress_bar(fit.tint)),
        single_line(fit.label).size(11).color(fit.tint),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);
    if opt.primary_and_shard_files.len() > 1 {
        info = info.push(tag(
            format!("{} shards", opt.primary_and_shard_files.len()),
            theme::p().text_muted,
        ));
    }
    if opt.mmproj_file.is_some() {
        info = info.push(tag("mmproj", theme::p().text_secondary));
    }

    let select = button(info.wrap())
        .width(Fill)
        .padding([7, 10])
        .style(theme::list_item_button(is_selected))
        .on_press(UiMessage::HubSelectQuant(opt.quant_label.clone()));

    split_row(
        select,
        quant_action(state, repo_id, &opt.quant_label, false),
    )
}

fn quant_action(
    state: &AppState,
    repo_id: &str,
    quant_label: &str,
    prominent: bool,
) -> Element<'static, UiMessage> {
    let download_tone = if prominent {
        Tone::Primary
    } else {
        Tone::Subtle
    };
    let use_label = if prominent { "Use in chat" } else { "Use" };
    let download = UiMessage::HubStartDownload {
        repo_id: repo_id.to_owned(),
        quant_label: quant_label.to_owned(),
    };
    let Some(job) = state.hub.download_for(repo_id, quant_label) else {
        return icon_label_button(Icon::Download, "Download", download_tone, Some(download));
    };
    match job.state {
        DownloadState::Completed => {
            let model_id = format!("{repo_id}:{quant_label}");
            if state.models.iter().any(|m| m.id == model_id) {
                icon_label_button(
                    Icon::Chat,
                    use_label,
                    Tone::Primary,
                    Some(UiMessage::OpenDownloadedInChat(model_id)),
                )
            } else {
                icon_label_button(Icon::Download, "Download", download_tone, Some(download))
            }
        }
        DownloadState::Queued | DownloadState::Downloading | DownloadState::Verifying => {
            icon_label_button(
                Icon::Download,
                "Queued",
                Tone::Ghost,
                Some(UiMessage::ToggleDownloadDrawer),
            )
        }
        DownloadState::Paused | DownloadState::Failed => icon_label_button(
            Icon::Play,
            "Resume",
            download_tone,
            Some(UiMessage::ResumeDownload(job.id.clone())),
        ),
        DownloadState::Cancelled => {
            icon_label_button(Icon::Download, "Download", download_tone, Some(download))
        }
    }
}

fn readme_section(state: &AppState) -> Element<'_, UiMessage> {
    let body: Element<'_, UiMessage> = match &state.hub.readme_markdown {
        Some(content) => markdown::view(content.items(), theme::markdown_settings())
            .map(UiMessage::MarkdownLinkClicked),
        None => text("No README.md available for this repository.")
            .size(12.5)
            .color(theme::p().text_muted)
            .into(),
    };
    column![section_label("MODEL CARD"), body]
        .spacing(theme::SPACE_MD)
        .width(Fill)
        .into()
}
