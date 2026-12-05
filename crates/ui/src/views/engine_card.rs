use iced::widget::{button, column, container, pick_list, progress_bar, row, space, text};
use iced::{Center, Element, Fill};
use yali_core::{EngineInstallPhase, EngineInstallProgress};

use crate::message::{ActiveView, UiMessage, format_bytes_gib};
use crate::server_state::EngineBackendOption;
use crate::state::AppState;
use crate::theme;

pub fn settings_card(state: &AppState) -> Element<'_, UiMessage> {
    let installing = state.server.is_installing_engine();
    let (badge_label, badge_color) = if installing {
        ("Installing…", theme::ACCENT)
    } else if state.server.engine_configured {
        ("Engine Ready", theme::SUCCESS)
    } else if !state.settings.llama_binary_path.trim().is_empty() {
        ("Binary Not Found", theme::WARNING)
    } else {
        ("Not Configured", theme::WARNING)
    };

    let backend_picker = pick_list(
        EngineBackendOption::ALL,
        Some(state.server.engine_backend),
        |opt| UiMessage::EngineBackendSelected(opt.0),
    )
    .text_size(13)
    .padding([6, 10])
    .style(theme::studio_pick_list);

    let install_btn = button(text("Install / Update Engine Automatically").size(12.5))
        .padding([7, 14])
        .style(theme::primary_button)
        .on_press_maybe((!installing).then_some(UiMessage::InstallEngine));

    let mut body = column![
        row![
            text("Install / Update Engine Automatically")
                .size(14)
                .color(theme::TEXT_PRIMARY),
            space::horizontal(),
            container(text(badge_label).size(11))
                .padding([2, 8])
                .style(theme::pill_badge(badge_color)),
        ]
        .align_y(Center),
        text("Downloads official ggml-org/llama.cpp release binary + companion shared libraries")
            .size(12)
            .color(theme::TEXT_SECONDARY),
        row![
            text("Backend:").size(12.5).color(theme::TEXT_SECONDARY),
            backend_picker,
            install_btn,
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
    ]
    .spacing(theme::SPACE_SM);

    if let Some(progress) = &state.server.engine_install {
        body = body.push(render_install_progress(progress));
    }

    container(body)
        .width(Fill)
        .padding(theme::SPACE_MD)
        .style(theme::surface_card)
        .into()
}

pub fn contextual_install_card(state: &AppState) -> Option<Element<'_, UiMessage>> {
    let installing = state.server.is_installing_engine();
    if state.server.engine_configured && !installing {
        return None;
    }

    let picker = pick_list(
        EngineBackendOption::ALL,
        Some(state.server.engine_backend),
        |opt| UiMessage::EngineBackendSelected(opt.0),
    )
    .text_size(12)
    .padding([5, 8])
    .style(theme::studio_pick_list);

    let install_btn = button(text("Install llama-server").size(12))
        .padding([6, 12])
        .style(theme::primary_button)
        .on_press_maybe((!installing).then_some(UiMessage::InstallEngine));

    let mut content = column![
        row![
            column![
                text("Local GGUF runtime required")
                    .size(13)
                    .color(theme::TEXT_PRIMARY),
                text("Install official llama.cpp in 1 click or point to an existing binary in Settings.")
                    .size(11.5)
                    .color(theme::TEXT_SECONDARY),
            ]
            .spacing(2),
            space::horizontal(),
            picker,
            install_btn,
            button(text("Settings").size(11.5))
                .padding([5, 10])
                .style(theme::subtle_button)
                .on_press(UiMessage::SwitchView(ActiveView::Settings)),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
    ]
    .spacing(theme::SPACE_XS);

    if let Some(progress) = &state.server.engine_install {
        content = content.push(render_install_progress(progress));
    }

    Some(
        container(content)
            .width(Fill)
            .padding(theme::SPACE_MD)
            .style(theme::surface_card)
            .into(),
    )
}

fn render_install_progress(progress: &EngineInstallProgress) -> Element<'_, UiMessage> {
    let summary = format_progress_line(progress);
    let pct = compute_progress_percent(progress);

    if progress.phase.is_active() {
        column![
            text(summary).size(12).color(theme::TEXT_SECONDARY),
            container(
                progress_bar(0.0..=100.0, pct).style(theme::studio_progress_bar(theme::ACCENT))
            )
            .height(6)
            .width(Fill),
        ]
        .spacing(4)
        .into()
    } else {
        let color = match progress.phase {
            EngineInstallPhase::Completed => theme::SUCCESS,
            EngineInstallPhase::Failed => theme::DANGER,
            _ => theme::TEXT_SECONDARY,
        };
        text(summary).size(12).color(color).into()
    }
}

fn compute_progress_percent(progress: &EngineInstallProgress) -> f32 {
    match progress.phase {
        EngineInstallPhase::ResolvingRelease => 8.0,
        EngineInstallPhase::Downloading => match progress.total_bytes {
            Some(total) if total > 0 => ((progress.downloaded_bytes as f64 / total as f64) * 80.0
                + 8.0)
                .clamp(8.0, 88.0) as f32,
            _ => 45.0,
        },
        EngineInstallPhase::Extracting => 92.0,
        EngineInstallPhase::Verifying => 97.0,
        EngineInstallPhase::Completed => 100.0,
        EngineInstallPhase::Failed => 0.0,
    }
}

fn format_progress_line(p: &EngineInstallProgress) -> String {
    let asset = p.asset_name.as_deref().unwrap_or("llama-server");
    match p.phase {
        EngineInstallPhase::ResolvingRelease => {
            format!(
                "Querying latest ggml-org/llama.cpp release ({})…",
                p.backend
            )
        }
        EngineInstallPhase::Downloading => {
            let dl = format_bytes_gib(p.downloaded_bytes);
            let tot = p
                .total_bytes
                .map_or_else(|| "?".to_owned(), format_bytes_gib);
            let speed_mib = (p.speed_bps as f64) / (1024.0 * 1024.0);
            format!("Downloading {asset}: {dl} / {tot} ({speed_mib:.1} MiB/s)")
        }
        EngineInstallPhase::Extracting => {
            format!("Extracting {asset} + companion shared libraries…")
        }
        EngineInstallPhase::Verifying => "Verifying llama-server --version…".to_owned(),
        EngineInstallPhase::Completed => {
            let tag = p.release_tag.as_deref().unwrap_or("latest");
            let ver = p.version_output.as_deref().unwrap_or("verified");
            format!("Installed {tag} ({}) — {ver}", p.backend)
        }
        EngineInstallPhase::Failed => {
            format!(
                "Engine install failed: {}",
                p.error.as_deref().unwrap_or("unknown error")
            )
        }
    }
}
