use iced::font::{self, Font};
use iced::widget::{button, column, container, progress_bar, row, rule, scrollable, space, text};
use iced::{Center, Color, Element, Fill};
use yali_core::{DownloadJob, DownloadState};

use crate::message::{ActiveView, LibraryTab, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::hub::{format_eta, format_size_gb, format_speed_mbps};

const DRAWER_HEIGHT: f32 = 212.0;

pub fn drawer_view(state: &AppState) -> Element<'_, UiMessage> {
    let bold = Font {
        weight: font::Weight::Semibold,
        ..Font::default()
    };
    let active = state.hub.active_download_count();
    let header = row![
        text!(
            "Download Manager · {active} active / {} total",
            state.hub.downloads.len()
        )
        .size(12.5)
        .font(bold)
        .color(theme::TEXT_PRIMARY),
        space::horizontal(),
        button(text("Open in Library").size(11.5))
            .padding([4, 8])
            .style(theme::subtle_button)
            .on_press(UiMessage::SwitchView(ActiveView::Library)),
        button(text("Hide").size(11.5))
            .padding([4, 8])
            .style(theme::ghost_button)
            .on_press(UiMessage::ToggleDownloadDrawer),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    let body = render_jobs_body(state, true);

    container(
        column![header, rule::horizontal(1), body]
            .spacing(theme::SPACE_SM)
            .padding([theme::SPACE_SM, theme::SPACE_MD])
            .width(Fill)
            .height(Fill),
    )
    .width(Fill)
    .height(DRAWER_HEIGHT)
    .style(theme::sidebar_shell)
    .into()
}

pub fn full_list_view(state: &AppState) -> Element<'_, UiMessage> {
    let body = render_jobs_body(state, false);
    container(body)
        .width(Fill)
        .height(Fill)
        .padding(theme::SPACE_LG)
        .into()
}

fn render_jobs_body(state: &AppState, compact: bool) -> Element<'_, UiMessage> {
    if state.hub.downloads.is_empty() {
        let empty = row![
            text("No downloads yet. Browse Hugging Face GGUF models to start downloading.")
                .size(12.5)
                .color(theme::TEXT_MUTED),
            space::horizontal(),
            button(text("Open Model Search").size(12))
                .padding([5, 10])
                .style(theme::primary_button)
                .on_press(UiMessage::SwitchView(ActiveView::ModelSearch)),
        ]
        .align_y(Center);
        return container(empty)
            .width(Fill)
            .padding(theme::SPACE_MD)
            .style(theme::surface_card)
            .into();
    }

    let rows = state
        .hub
        .downloads
        .iter()
        .map(|job| render_download_row(job, compact));
    scrollable(column(rows).spacing(theme::SPACE_SM).width(Fill))
        .width(Fill)
        .height(Fill)
        .style(theme::studio_scrollable)
        .into()
}

fn render_download_row(job: &DownloadJob, compact: bool) -> Element<'_, UiMessage> {
    let (state_label, state_color) = download_state_style(job.state);
    let pct = if job.total_bytes == 0 {
        0.0_f32
    } else {
        ((job.downloaded_bytes as f64 / job.total_bytes as f64) * 100.0).clamp(0.0, 100.0) as f32
    };

    let header = row![
        text(&job.repo_id).size(13).color(theme::TEXT_PRIMARY),
        container(text(&job.quant_label).size(10.5))
            .padding([1, 6])
            .style(theme::pill_badge(theme::ACCENT)),
        container(text(state_label).size(10.5))
            .padding([1, 6])
            .style(theme::pill_badge(state_color)),
        space::horizontal(),
        render_job_actions(job),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    let bar = progress_bar(0.0..=100.0, pct)
        .length(Fill)
        .girth(if compact { 5.0 } else { 7.0 })
        .style(theme::studio_progress_bar(state_color));

    let telemetry = format_telemetry_line(job, pct);
    let mut content = column![
        header,
        bar,
        text(telemetry).size(11.5).color(theme::TEXT_SECONDARY),
    ]
    .spacing(4)
    .width(Fill);

    if let Some(err) = &job.error {
        content = content.push(text(err).size(11).color(theme::DANGER));
    }

    container(content)
        .width(Fill)
        .padding([8, 12])
        .style(theme::surface_card)
        .into()
}

fn render_job_actions(job: &DownloadJob) -> Element<'_, UiMessage> {
    match job.state {
        DownloadState::Queued | DownloadState::Downloading => row![
            button(text("Pause").size(11.5))
                .padding([4, 9])
                .style(theme::subtle_button)
                .on_press(UiMessage::PauseDownload(job.id.clone())),
            button(text("Cancel").size(11.5))
                .padding([4, 9])
                .style(theme::danger_button)
                .on_press(UiMessage::CancelDownload(job.id.clone())),
        ]
        .spacing(6)
        .into(),
        DownloadState::Paused | DownloadState::Failed => row![
            button(text("Resume").size(11.5))
                .padding([4, 9])
                .style(theme::primary_button)
                .on_press(UiMessage::ResumeDownload(job.id.clone())),
            button(text("Cancel").size(11.5))
                .padding([4, 9])
                .style(theme::danger_button)
                .on_press(UiMessage::CancelDownload(job.id.clone())),
        ]
        .spacing(6)
        .into(),
        DownloadState::Verifying => text("Verifying SHA-256 & GGUF…")
            .size(11.5)
            .color(theme::ACCENT)
            .into(),
        DownloadState::Completed => {
            let model_id = format!("{}:{}", job.repo_id, job.quant_label);
            button(text("Open in Chat").size(11.5))
                .padding([4, 10])
                .style(theme::primary_button)
                .on_press(UiMessage::OpenDownloadedInChat(model_id))
                .into()
        }
        DownloadState::Cancelled => button(text("Library").size(11.5))
            .padding([4, 9])
            .style(theme::ghost_button)
            .on_press(UiMessage::SelectLibraryTab(LibraryTab::Downloads))
            .into(),
    }
}

fn format_telemetry_line(job: &DownloadJob, pct: f32) -> String {
    let progress = format!(
        "{} / {} ({:.1}%)",
        format_size_gb(job.downloaded_bytes),
        format_size_gb(job.total_bytes),
        pct
    );
    if job.state == DownloadState::Downloading {
        format!(
            "{progress} · {} · ETA {}",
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
        DownloadState::Paused => ("Paused", theme::WARNING),
        DownloadState::Verifying => ("Verifying", theme::ACCENT),
        DownloadState::Completed => ("Completed", theme::SUCCESS),
        DownloadState::Failed => ("Failed", theme::DANGER),
        DownloadState::Cancelled => ("Cancelled", theme::TEXT_MUTED),
    }
}
