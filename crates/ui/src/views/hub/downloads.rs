use iced::widget::{column, container, progress_bar, row, scrollable, space, text};
use iced::{Center, Color, Element, Fill, Font};
use yali_core::{DownloadJob, DownloadState};

use crate::icons::Icon;
use crate::message::{ActiveView, LibraryTab, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::hub::{format_eta, format_size_gb, format_speed_mbps};
use crate::views::widgets::{
    Tone, empty_state, hairline_h, icon_button, icon_label_button, section_label, tag,
};

const DRAWER_HEIGHT: f32 = 220.0;

pub fn drawer_view(state: &AppState) -> Element<'_, UiMessage> {
    let active = state.hub.active_download_count();
    let header = row![
        section_label("DOWNLOADS"),
        text!("{active} active · {} total", state.hub.downloads.len())
            .size(11.5)
            .color(theme::TEXT_MUTED),
        space::horizontal(),
        icon_label_button(
            Icon::Library,
            "Open in Library",
            Tone::Ghost,
            Some(UiMessage::SwitchView(ActiveView::Library)),
        ),
        icon_button(
            Icon::XClose,
            "Hide downloads",
            Some(UiMessage::ToggleDownloadDrawer)
        ),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    container(
        column![header, jobs_body(state)]
            .spacing(theme::SPACE_SM)
            .padding([theme::SPACE_SM, theme::SPACE_LG])
            .width(Fill)
            .height(Fill),
    )
    .width(Fill)
    .height(DRAWER_HEIGHT)
    .style(theme::shell)
    .into()
}

pub fn full_list_view(state: &AppState) -> Element<'_, UiMessage> {
    container(jobs_body(state))
        .width(Fill)
        .height(Fill)
        .padding([theme::SPACE_LG, theme::SPACE_XL])
        .into()
}

fn jobs_body(state: &AppState) -> Element<'_, UiMessage> {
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
        rows = rows.push(download_row(job));
    }
    scrollable(rows)
        .height(Fill)
        .style(theme::studio_scrollable)
        .into()
}

fn download_row(job: &DownloadJob) -> Element<'_, UiMessage> {
    let (state_label, state_color) = download_state_style(job.state);
    let pct = if job.total_bytes == 0 {
        0.0_f32
    } else {
        ((job.downloaded_bytes as f64 / job.total_bytes as f64) * 100.0).clamp(0.0, 100.0) as f32
    };

    let header = row![
        text(&job.repo_id).size(13).color(theme::TEXT_PRIMARY),
        tag(job.quant_label.as_str(), theme::TEXT_SECONDARY),
        text(state_label).size(11.5).color(state_color),
        space::horizontal(),
        job_actions(job),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    let mut content = column![
        header,
        progress_bar(0.0..=100.0, pct)
            .length(Fill)
            .girth(3)
            .style(theme::studio_progress_bar(state_color)),
        text(telemetry_line(job, pct))
            .size(11)
            .font(Font::MONOSPACE)
            .color(theme::TEXT_MUTED),
    ]
    .spacing(6)
    .width(Fill);
    if let Some(err) = &job.error {
        content = content.push(text(err).size(11).color(theme::DANGER));
    }
    container(content).padding([10, 0]).into()
}

fn job_actions(job: &DownloadJob) -> Element<'_, UiMessage> {
    let cancel = icon_button(
        Icon::XClose,
        "Cancel download",
        Some(UiMessage::CancelDownload(job.id.clone())),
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
        DownloadState::Verifying => text("Verifying SHA-256 & GGUF…")
            .size(11.5)
            .color(theme::TEXT_SECONDARY)
            .into(),
        DownloadState::Completed => icon_label_button(
            Icon::Chat,
            "Use in chat",
            Tone::Primary,
            Some(UiMessage::OpenDownloadedInChat(format!(
                "{}:{}",
                job.repo_id, job.quant_label
            ))),
        ),
        DownloadState::Cancelled => icon_label_button(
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
    match state {
        DownloadState::Queued => ("Queued", theme::TEXT_SECONDARY),
        DownloadState::Downloading => ("Downloading", theme::ACCENT),
        DownloadState::Paused => ("Paused", theme::TEXT_MUTED),
        DownloadState::Verifying => ("Verifying", theme::ACCENT),
        DownloadState::Completed => ("Completed", theme::SUCCESS),
        DownloadState::Failed => ("Failed", theme::DANGER),
        DownloadState::Cancelled => ("Cancelled", theme::TEXT_MUTED),
    }
}
