use iced::widget::{
    Space, column, container, mouse_area, opaque, progress_bar, row, scrollable, text,
};
use iced::{Alignment, Center, Color, Element, Fill, Font, Length, Padding};
use yali_core::{DownloadJob, DownloadState};

use crate::icons::Icon;
use crate::message::{ActiveView, LibraryTab, PendingConfirm, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::hub::{format_eta, format_size_gb, format_speed_mbps};
use crate::views::widgets::{
    TOP_BAR_HEIGHT, Tone, count_pill, empty_state, hairline_h, icon_button, icon_label_button,
    single_line, split_row, tag, text_button, wrapped,
};

const DRAWER_LIST_HEIGHT: f32 = 240.0;
const POPOVER_WIDTH: f32 = 520.0;

pub fn backdrop<'a>() -> Element<'a, UiMessage> {
    opaque(
        mouse_area(Space::new().width(Fill).height(Fill))
            .on_press(UiMessage::CloseDownloadDrawer)
            .on_scroll(|_| UiMessage::Ignore),
    )
}

pub fn popover_view(state: &AppState) -> Element<'_, UiMessage> {
    let active = state.hub.active_download_count();
    let trailing = row![
        count_pill(format!(
            "{active} active · {} total",
            state.hub.downloads.len()
        )),
        icon_label_button(
            Icon::Library,
            "Open in Library",
            Tone::Ghost,
            Some(UiMessage::SelectLibraryTab(LibraryTab::Downloads)),
        ),
        icon_button(
            Icon::XClose,
            "Hide downloads",
            Some(UiMessage::CloseDownloadDrawer),
        ),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    let header = split_row(
        single_line("Downloads").size(13.5).font(theme::SEMIBOLD),
        trailing,
    );
    let panel = opaque(
        container(
            column![header, jobs_list(state, Some(DRAWER_LIST_HEIGHT))].spacing(theme::SPACE_MD),
        )
        .width(Length::Fixed(POPOVER_WIDTH))
        .padding(theme::SPACE_LG)
        .style(theme::popover),
    );

    container(panel)
        .width(Fill)
        .align_x(Alignment::End)
        .padding(Padding {
            top: TOP_BAR_HEIGHT + 8.0,
            right: theme::SPACE_XL,
            bottom: 0.0,
            left: theme::SPACE_XL,
        })
        .into()
}

pub fn jobs_list(state: &AppState, max_height: Option<f32>) -> Element<'_, UiMessage> {
    if state.hub.downloads.is_empty() && max_height.is_some() {
        return split_row(
            wrapped("No downloads yet. Browse Hugging Face GGUF models to grab a quantization that fits.")
                .size(12.5)
                .color(theme::p().text_muted),
            icon_label_button(
                Icon::Search,
                "Open Model Search",
                Tone::Primary,
                Some(UiMessage::SwitchView(ActiveView::ModelSearch)),
            ),
        );
    }
    if state.hub.downloads.is_empty() {
        return column![
            empty_state(
                Icon::Download,
                "No downloads yet",
                "Browse Hugging Face GGUF models and download a quantization that fits your hardware.",
            ),
            container(icon_label_button(
                Icon::Search,
                "Open Model Search",
                Tone::Primary,
                Some(UiMessage::SwitchView(ActiveView::ModelSearch)),
            ))
            .center_x(Fill),
        ]
        .into();
    }
    let mut rows = column![].width(Fill);
    for (idx, job) in state.hub.downloads.iter().enumerate() {
        if idx > 0 {
            rows = rows.push(hairline_h());
        }
        let model_id = format!("{}:{}", job.repo_id, job.quant_label);
        let installed = state.models.iter().any(|m| m.id == model_id);
        let confirming =
            state.pending_confirm.as_ref() == Some(&PendingConfirm::CancelDownload(job.id.clone()));
        rows = rows.push(download_row(job, installed, confirming));
    }
    match max_height {
        Some(limit) => container(scrollable(rows).style(theme::studio_scrollable))
            .max_height(limit)
            .into(),
        None => rows.into(),
    }
}

fn download_row(
    job: &DownloadJob,
    installed: bool,
    confirming_cancel: bool,
) -> Element<'_, UiMessage> {
    let pal = theme::p();
    let (state_label, state_color) = download_state_style(job.state);
    let pct = if job.total_bytes == 0 {
        0.0_f32
    } else {
        ((job.downloaded_bytes as f64 / job.total_bytes as f64) * 100.0).clamp(0.0, 100.0) as f32
    };

    let info = row![
        container(wrapped(&job.repo_id).size(13).color(pal.text)).width(Fill),
        tag(job.quant_label.as_str(), pal.text_secondary),
        single_line(state_label).size(11.5).color(state_color),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    let mut content = column![
        split_row(info, job_actions(job, installed, confirming_cancel)),
        progress_bar(0.0..=100.0, pct)
            .length(Fill)
            .girth(4)
            .style(theme::studio_progress_bar(state_color)),
        single_line(telemetry_line(job, pct))
            .size(11)
            .font(Font::MONOSPACE)
            .color(pal.text_muted),
    ]
    .spacing(6)
    .width(Fill);
    if let Some(err) = &job.error {
        content = content.push(wrapped(err).size(11).color(theme::DANGER));
    }
    container(content).padding([10, 0]).into()
}

fn confirm_cancel_actions(id: yali_core::DownloadId) -> Element<'static, UiMessage> {
    row![
        text_button(
            "Confirm?",
            Tone::Danger,
            Some(UiMessage::CancelDownload(id))
        ),
        text_button("Cancel", Tone::Ghost, Some(UiMessage::CancelConfirm)),
    ]
    .spacing(4)
    .align_y(Center)
    .into()
}

fn job_actions(
    job: &DownloadJob,
    installed: bool,
    confirming_cancel: bool,
) -> Element<'_, UiMessage> {
    if confirming_cancel {
        return confirm_cancel_actions(job.id.clone());
    }
    let cancel = icon_button(
        Icon::XClose,
        "Cancel download",
        Some(UiMessage::RequestConfirm(PendingConfirm::CancelDownload(
            job.id.clone(),
        ))),
    );
    match job.state {
        DownloadState::Queued | DownloadState::Downloading => row![
            icon_button(
                Icon::Pause,
                "Pause",
                Some(UiMessage::PauseDownload(job.id.clone()))
            ),
            cancel,
        ]
        .spacing(2)
        .into(),
        DownloadState::Paused | DownloadState::Failed => row![
            icon_button(
                Icon::Play,
                "Resume",
                Some(UiMessage::ResumeDownload(job.id.clone()))
            ),
            cancel,
        ]
        .spacing(2)
        .into(),
        DownloadState::Verifying => text("Verifying…")
            .size(11.5)
            .color(theme::p().text_secondary)
            .into(),
        DownloadState::Completed if installed => icon_label_button(
            Icon::Chat,
            "Use in chat",
            Tone::Primary,
            Some(UiMessage::OpenDownloadedInChat(format!(
                "{}:{}",
                job.repo_id, job.quant_label
            ))),
        ),
        DownloadState::Completed | DownloadState::Cancelled => icon_label_button(
            Icon::Library,
            "Library",
            Tone::Ghost,
            Some(UiMessage::SelectLibraryTab(LibraryTab::Downloads)),
        ),
    }
}

fn telemetry_line(job: &DownloadJob, pct: f32) -> String {
    let progress = format!(
        "{} / {}  {:.1}%",
        format_size_gb(job.downloaded_bytes),
        format_size_gb(job.total_bytes),
        pct
    );
    if job.state == DownloadState::Downloading {
        format!(
            "{progress}  ·  {}  ·  ETA {}",
            format_speed_mbps(job.speed_bps),
            format_eta(job.eta_secs)
        )
    } else {
        progress
    }
}

fn download_state_style(state: DownloadState) -> (&'static str, Color) {
    let pal = theme::p();
    match state {
        DownloadState::Queued => ("Queued", pal.text_secondary),
        DownloadState::Downloading => ("Downloading", pal.accent),
        DownloadState::Paused => ("Paused", pal.text_muted),
        DownloadState::Verifying => ("Verifying", pal.accent),
        DownloadState::Completed => ("Completed", theme::SUCCESS),
        DownloadState::Failed => ("Failed", theme::DANGER),
        DownloadState::Cancelled => ("Cancelled", pal.text_muted),
    }
}
