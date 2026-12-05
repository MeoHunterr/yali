use iced::font::{self, Font};
use iced::widget::{button, column, container, markdown, row, rule, scrollable, space, text};
use iced::{Center, Element, Fill, FillPortion};
use yali_core::{DownloadState, HubModelDetails, QuantOption};

use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::hub::{fit_verdict_style, format_compact_count, format_size_gb};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    if state.hub.details_loading && state.hub.selected_details.is_none() {
        return container(
            text("Loading repository metadata & quantization options…")
                .size(13)
                .color(theme::TEXT_MUTED),
        )
        .width(FillPortion(6))
        .height(Fill)
        .padding(theme::SPACE_LG)
        .into();
    }

    let Some(details) = &state.hub.selected_details else {
        return container(
            column![
                text("Model Inspector")
                    .size(15)
                    .color(theme::TEXT_PRIMARY),
                text("Select a model from the results list to inspect quantization options, VRAM fit verdicts, and its README model card.")
                    .size(12.5)
                    .color(theme::TEXT_MUTED),
            ]
            .spacing(theme::SPACE_SM),
        )
        .width(FillPortion(6))
        .height(Fill)
        .padding(theme::SPACE_LG)
        .into();
    };

    let header = render_inspector_header(state, details);
    let quants = render_quant_options(state, details);
    let readme = render_readme_section(state);

    let scroll_body = scrollable(
        column![quants, rule::horizontal(1), readme]
            .spacing(theme::SPACE_MD)
            .padding(theme::SPACE_MD)
            .width(Fill),
    )
    .width(Fill)
    .height(Fill)
    .style(theme::studio_scrollable);

    column![header, scroll_body]
        .width(FillPortion(6))
        .height(Fill)
        .into()
}

fn render_inspector_header<'a>(
    state: &'a AppState,
    details: &'a HubModelDetails,
) -> Element<'a, UiMessage> {
    let bold = Font {
        weight: font::Weight::Bold,
        ..Font::default()
    };
    let repo_id = &details.summary.repo_id;
    let copied = state.hub.copied_repo_id.as_deref() == Some(repo_id.as_str());
    let copy_label = if copied { "Copied ✓" } else { "Copy ID" };

    let title_row = row![
        text(repo_id).size(15).font(bold).color(theme::TEXT_PRIMARY),
        space::horizontal(),
        button(text(copy_label).size(11.5))
            .padding([4, 9])
            .style(theme::subtle_button)
            .on_press(UiMessage::HubCopyRepoId(repo_id.clone())),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    let stats_row = row![
        text!(
            "↓ {} downloads",
            format_compact_count(details.summary.downloads)
        )
        .size(12)
        .color(theme::TEXT_SECONDARY),
        text!("♥ {} likes", format_compact_count(details.summary.likes))
            .size(12)
            .color(theme::TEXT_SECONDARY),
        space::horizontal(),
        text(if state.hub.details_loading {
            "Refreshing…"
        } else {
            ""
        })
        .size(11)
        .color(theme::TEXT_MUTED),
    ]
    .spacing(theme::SPACE_MD)
    .align_y(Center);

    let pills = render_metadata_pills(details);

    container(column![title_row, stats_row, pills].spacing(6).width(Fill))
        .width(Fill)
        .padding([12, 16])
        .style(theme::header_bar)
        .into()
}

fn render_metadata_pills(details: &HubModelDetails) -> Element<'_, UiMessage> {
    let mut pills = row![].spacing(6).align_y(Center);
    if let Some(params) = &details.summary.parameter_label {
        pills = pills.push(meta_pill(format!("PARAMS {params}"), theme::ACCENT));
    }
    if let Some(arch) = &details.summary.architecture {
        pills = pills.push(meta_pill(format!("ARCH {arch}"), theme::TEXT_SECONDARY));
    }
    if let Some(ctx) = details.context_length {
        let ctx_label = if ctx >= 1024 {
            format!("CTX {}K", ctx / 1024)
        } else {
            format!("CTX {ctx}")
        };
        pills = pills.push(meta_pill(ctx_label, theme::SUCCESS));
    }
    pills = pills.push(meta_pill("GGUF".to_owned(), theme::WARNING));
    pills.into()
}

fn meta_pill(label: String, tint: iced::Color) -> Element<'static, UiMessage> {
    container(text(label).size(10.5).font(Font::MONOSPACE))
        .padding([2, 7])
        .style(theme::pill_badge(tint))
        .into()
}

fn render_quant_options<'a>(
    state: &'a AppState,
    details: &'a HubModelDetails,
) -> Element<'a, UiMessage> {
    let semibold = Font {
        weight: font::Weight::Semibold,
        ..Font::default()
    };
    if details.quant_options.is_empty() {
        return container(
            text("No downloadable GGUF quantization files detected in this repository.")
                .size(12.5)
                .color(theme::TEXT_MUTED),
        )
        .width(Fill)
        .padding(theme::SPACE_MD)
        .style(theme::surface_card)
        .into();
    }

    let selected_label = state.hub.selected_quant().map(|q| q.quant_label.as_str());
    let cards = details.quant_options.iter().map(|opt| {
        render_quant_card(
            state,
            &details.summary.repo_id,
            opt,
            selected_label == Some(opt.quant_label.as_str()),
        )
    });

    column![
        text!("Download Options ({})", details.quant_options.len())
            .size(13.5)
            .font(semibold)
            .color(theme::TEXT_PRIMARY),
        column(cards).spacing(theme::SPACE_SM).width(Fill),
    ]
    .spacing(theme::SPACE_SM)
    .width(Fill)
    .into()
}

fn render_quant_card<'a>(
    state: &'a AppState,
    repo_id: &'a str,
    opt: &'a QuantOption,
    is_selected: bool,
) -> Element<'a, UiMessage> {
    let (fit_label, fit_color) = fit_verdict_style(opt.fit_verdict);
    let mut left_top = row![
        text(&opt.quant_label)
            .size(13)
            .font(Font::MONOSPACE)
            .color(theme::TEXT_PRIMARY),
        text(format_size_gb(opt.total_bytes))
            .size(12)
            .color(theme::TEXT_SECONDARY),
        container(text(fit_label).size(10.5))
            .padding([2, 7])
            .style(theme::pill_badge(fit_color)),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    if opt.primary_and_shard_files.len() > 1 {
        left_top = left_top.push(meta_pill(
            format!("{} shards", opt.primary_and_shard_files.len()),
            theme::TEXT_MUTED,
        ));
    }
    if opt.mmproj_file.is_some() {
        left_top = left_top.push(meta_pill("+ mmproj".to_owned(), theme::ACCENT));
    }

    let select_btn = button(left_top)
        .width(Fill)
        .padding([6, 8])
        .style(theme::conversation_row_button(is_selected))
        .on_press(UiMessage::HubSelectQuant(opt.quant_label.clone()));

    let action_btn = render_quant_action(state, repo_id, &opt.quant_label);

    container(
        row![select_btn, action_btn]
            .spacing(theme::SPACE_SM)
            .align_y(Center),
    )
    .width(Fill)
    .padding([4, 6])
    .style(theme::surface_card)
    .into()
}

fn render_quant_action(
    state: &AppState,
    repo_id: &str,
    quant_label: &str,
) -> Element<'static, UiMessage> {
    if let Some(job) = state.hub.download_for(repo_id, quant_label) {
        return match job.state {
            DownloadState::Completed => {
                let model_id = format!("{repo_id}:{quant_label}");
                button(text("Open in Chat").size(11.5))
                    .padding([6, 10])
                    .style(theme::primary_button)
                    .on_press(UiMessage::OpenDownloadedInChat(model_id))
                    .into()
            }
            DownloadState::Queued | DownloadState::Downloading | DownloadState::Verifying => {
                button(text("In Queue").size(11.5))
                    .padding([6, 10])
                    .style(theme::subtle_button)
                    .on_press(UiMessage::ToggleDownloadDrawer)
                    .into()
            }
            DownloadState::Paused | DownloadState::Failed => button(text("Resume").size(11.5))
                .padding([6, 10])
                .style(theme::primary_button)
                .on_press(UiMessage::ResumeDownload(job.id.clone()))
                .into(),
            DownloadState::Cancelled => download_button(repo_id, quant_label),
        };
    }
    download_button(repo_id, quant_label)
}

fn download_button(repo_id: &str, quant_label: &str) -> Element<'static, UiMessage> {
    button(text("Download").size(12))
        .padding([6, 12])
        .style(theme::primary_button)
        .on_press(UiMessage::HubStartDownload {
            repo_id: repo_id.to_owned(),
            quant_label: quant_label.to_owned(),
        })
        .into()
}

fn render_readme_section(state: &AppState) -> Element<'_, UiMessage> {
    let semibold = Font {
        weight: font::Weight::Semibold,
        ..Font::default()
    };
    let body: Element<'_, UiMessage> = match &state.hub.readme_markdown {
        Some(content) => markdown::view(content.items(), theme::markdown_settings())
            .map(UiMessage::MarkdownLinkClicked),
        None => text("No README.md available for this repository.")
            .size(12.5)
            .color(theme::TEXT_MUTED)
            .into(),
    };

    column![
        text("Model Card (README.md)")
            .size(13.5)
            .font(semibold)
            .color(theme::TEXT_PRIMARY),
        container(body)
            .width(Fill)
            .padding(theme::SPACE_MD)
            .style(theme::surface_card),
    ]
    .spacing(theme::SPACE_SM)
    .width(Fill)
    .into()
}
