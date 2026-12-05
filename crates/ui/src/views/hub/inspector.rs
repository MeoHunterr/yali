use iced::widget::{
    button, column, container, markdown, progress_bar, row, scrollable, space, text,
};
use iced::{Center, Element, Fill, Font};
use yali_core::{DownloadState, HubModelDetails, QuantOption};

use crate::icons::Icon;
use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::hub::{fit_verdict_style, format_compact_count, format_size_gb};
use crate::views::widgets::{
    Tone, empty_state, hairline_h, icon_button, icon_label_button, section_label, tag,
};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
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
            "Model inspector",
            "Select a model to compare quantizations, check VRAM fit, and read its model card.",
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
        .padding([theme::SPACE_LG, theme::SPACE_XL])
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
    let title_row = row![
        text(repo_id)
            .size(15)
            .font(theme::SEMIBOLD)
            .color(theme::TEXT_PRIMARY),
        icon_button(
            if copied { Icon::Check } else { Icon::Copy },
            if copied { "Copied" } else { "Copy repo ID" },
            Some(UiMessage::HubCopyRepoId(repo_id.clone())),
        ),
        space::horizontal(),
        text(if state.hub.details_loading {
            "Refreshing…"
        } else {
            ""
        })
        .size(11)
        .color(theme::TEXT_MUTED),
    ]
    .spacing(theme::SPACE_XS)
    .align_y(Center);

    let mut pills = row![
        text!(
            "{} downloads · {} likes",
            format_compact_count(details.summary.downloads),
            format_compact_count(details.summary.likes)
        )
        .size(12)
        .color(theme::TEXT_SECONDARY),
    ]
    .spacing(6)
    .align_y(Center);
    if let Some(params) = &details.summary.parameter_label {
        pills = pills.push(tag(format!("{params} params"), theme::TEXT_SECONDARY));
    }
    if let Some(arch) = &details.summary.architecture {
        pills = pills.push(tag(arch.as_str(), theme::TEXT_SECONDARY));
    }
    if let Some(ctx) = details.context_length {
        let label = if ctx >= 1024 {
            format!("{}K ctx", ctx / 1024)
        } else {
            format!("{ctx} ctx")
        };
        pills = pills.push(tag(label, theme::TEXT_SECONDARY));
    }
    column![title_row, pills].spacing(theme::SPACE_SM).into()
}

fn quant_options<'a>(state: &'a AppState, details: &'a HubModelDetails) -> Element<'a, UiMessage> {
    if details.quant_options.is_empty() {
        return text("No downloadable GGUF files were found in this repository.")
            .size(12.5)
            .color(theme::TEXT_MUTED)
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
    column![
        section_label("DOWNLOAD OPTIONS"),
        column(rows).spacing(2).width(Fill),
    ]
    .spacing(theme::SPACE_SM)
    .into()
}

fn quant_row<'a>(
    state: &'a AppState,
    repo_id: &'a str,
    opt: &'a QuantOption,
    is_selected: bool,
) -> Element<'a, UiMessage> {
    let fit = fit_verdict_style(opt.fit_verdict);
    let mut info = row![
        container(
            text(&opt.quant_label)
                .size(13)
                .font(Font::MONOSPACE)
                .color(theme::TEXT_PRIMARY)
        )
        .width(110),
        container(
            text(format_size_gb(opt.total_bytes))
                .size(12)
                .color(theme::TEXT_SECONDARY)
        )
        .width(72),
        progress_bar(0.0..=1.0, fit.bar_level)
            .length(56)
            .girth(3)
            .style(theme::studio_progress_bar(fit.tint)),
        text(fit.label).size(11.5).color(fit.tint),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);
    if opt.primary_and_shard_files.len() > 1 {
        info = info.push(tag(
            format!("{} shards", opt.primary_and_shard_files.len()),
            theme::TEXT_MUTED,
        ));
    }
    if opt.mmproj_file.is_some() {
        info = info.push(tag("mmproj", theme::TEXT_SECONDARY));
    }

    let select = button(info)
        .width(Fill)
        .padding([7, 10])
        .style(theme::list_item_button(is_selected))
        .on_press(UiMessage::HubSelectQuant(opt.quant_label.clone()));

    row![select, quant_action(state, repo_id, &opt.quant_label)]
        .spacing(theme::SPACE_SM)
        .align_y(Center)
        .into()
}

fn quant_action(state: &AppState, repo_id: &str, quant_label: &str) -> Element<'static, UiMessage> {
    let download = UiMessage::HubStartDownload {
        repo_id: repo_id.to_owned(),
        quant_label: quant_label.to_owned(),
    };
    let Some(job) = state.hub.download_for(repo_id, quant_label) else {
        return icon_label_button(Icon::Download, "Download", Tone::Subtle, Some(download));
    };
    match job.state {
        DownloadState::Completed => icon_label_button(
            Icon::Chat,
            "Use",
            Tone::Primary,
            Some(UiMessage::OpenDownloadedInChat(format!(
                "{repo_id}:{quant_label}"
            ))),
        ),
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
            Tone::Subtle,
            Some(UiMessage::ResumeDownload(job.id.clone())),
        ),
        DownloadState::Cancelled => {
            icon_label_button(Icon::Download, "Download", Tone::Subtle, Some(download))
        }
    }
}

fn readme_section(state: &AppState) -> Element<'_, UiMessage> {
    let body: Element<'_, UiMessage> = match &state.hub.readme_markdown {
        Some(content) => markdown::view(content.items(), theme::markdown_settings())
            .map(UiMessage::MarkdownLinkClicked),
        None => text("No README.md available for this repository.")
            .size(12.5)
            .color(theme::TEXT_MUTED)
            .into(),
    };
    column![section_label("MODEL CARD"), body]
        .spacing(theme::SPACE_MD)
        .width(Fill)
        .into()
}
