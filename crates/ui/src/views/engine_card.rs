use iced::widget::{button, column, container, pick_list, progress_bar, row};
use iced::{Center, Color, Element, Fill};
use yali_core::{EngineInstallPhase, EngineInstallProgress};

use crate::icons::Icon;
use crate::message::{ActiveView, UiMessage, format_bytes_gib};
use crate::server_state::EngineBackendOption;
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{
    Tone, card, icon_label_button, single_line, split_row, status_pill, text_button, wrapped,
};

pub fn runtime_status(state: &AppState) -> (&'static str, Color) {
    if state.server.is_installing_engine() {
        ("Installing…", theme::p().accent)
    } else if state.server.engine_configured {
        ("Engine ready", theme::SUCCESS)
    } else if !state.settings.llama_binary_path.trim().is_empty() {
        ("Binary not found", theme::WARNING)
    } else {
        ("Not configured", theme::WARNING)
    }
}

fn backend_picker(state: &AppState) -> Element<'_, UiMessage> {
    pick_list(
        EngineBackendOption::ALL,
        Some(state.server.engine_backend),
        |opt| UiMessage::EngineBackendSelected(opt.0),
    )
    .text_size(12.5)
    .padding([7, 10])
    .style(theme::studio_pick_list)
    .menu_style(theme::studio_menu)
    .into()
}

pub fn library_runtime_section(state: &AppState) -> Element<'_, UiMessage> {
    let ready = state.server.engine_configured && !state.server.is_installing_engine();
    if ready && !state.layout.runtime_panel_expanded {
        let left = row![
            status_pill("Engine ready", theme::SUCCESS),
            single_line(format!("llama-server · {}", state.server.engine_backend))
                .size(12)
                .color(theme::p().text_secondary),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center);
        let toggle = button(
            single_line("Update / Change backend ▾")
                .size(11.5)
                .font(theme::SEMIBOLD)
                .color(theme::p().text_secondary),
        )
        .padding([5, 10])
        .style(theme::ghost_button)
        .on_press(UiMessage::ToggleRuntimePanel);
        return container(split_row(left, toggle))
            .width(Fill)
            .padding([8, 14])
            .style(theme::card)
            .into();
    }
    let collapse = ready.then(|| {
        text_button(
            "Collapse ▴",
            Tone::Ghost,
            Some(UiMessage::ToggleRuntimePanel),
        )
    });
    runtime_card_with_header_action(state, None, collapse)
}

pub fn runtime_card<'a>(
    state: &'a AppState,
    extra: Option<Element<'a, UiMessage>>,
) -> Element<'a, UiMessage> {
    runtime_card_with_header_action(state, extra, None)
}

fn runtime_card_with_header_action<'a>(
    state: &'a AppState,
    extra: Option<Element<'a, UiMessage>>,
    header_action: Option<Element<'a, UiMessage>>,
) -> Element<'a, UiMessage> {
    let installing = state.server.is_installing_engine();
    let (label, tint) = runtime_status(state);
    let controls = row![
        backend_picker(state),
        icon_label_button(
            Icon::Download,
            "Install / update",
            Tone::Primary,
            (!installing).then_some(UiMessage::InstallEngine),
        ),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    let mut body = column![split_row(
        wrapped("Official ggml-org/llama.cpp llama-server with companion shared libraries.")
            .size(12)
            .color(theme::p().text_secondary),
        controls,
    )]
    .spacing(theme::SPACE_MD);
    if let Some(progress) = &state.server.engine_install {
        body = body.push(render_install_progress(progress));
    }
    if let Some(more) = extra {
        body = body.push(more);
    }
    let trailing: Element<'a, UiMessage> = match header_action {
        Some(btn) => row![status_pill(label, tint), btn]
            .spacing(theme::SPACE_SM)
            .align_y(Center)
            .into(),
        None => status_pill(label, tint),
    };
    card("Local Inference Runtime", Some(trailing), body)
}

pub fn contextual_install_card(state: &AppState) -> Option<Element<'_, UiMessage>> {
    let installing = state.server.is_installing_engine();
    if state.server.engine_configured && !installing {
        return None;
    }
    let pal = theme::p();
    let info = column![
        single_line("Local GGUF runtime required")
            .size(13)
            .font(theme::SEMIBOLD)
            .color(pal.text),
        wrapped("Install official llama.cpp in one click or point to an existing binary.")
            .size(11.5)
            .color(pal.text_muted),
    ]
    .spacing(2);
    let controls = row![
        backend_picker(state),
        icon_label_button(
            Icon::Download,
            "Install",
            Tone::Primary,
            (!installing).then_some(UiMessage::InstallEngine),
        ),
        icon_label_button(
            Icon::Settings,
            "Settings",
            Tone::Ghost,
            Some(UiMessage::SwitchView(ActiveView::Settings)),
        ),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    let mut content = column![split_row(info, controls)].spacing(theme::SPACE_SM);
    if let Some(progress) = &state.server.engine_install {
        content = content.push(render_install_progress(progress));
    }
    Some(
        container(content)
            .width(Fill)
            .padding(theme::SPACE_MD)
            .style(theme::card)
            .into(),
    )
}

fn render_install_progress(progress: &EngineInstallProgress) -> Element<'_, UiMessage> {
    let summary = format_progress_line(progress);
    let pct = compute_progress_percent(progress);
    if progress.phase.is_active() {
        column![
            wrapped(summary).size(12).color(theme::p().text_secondary),
            progress_bar(0.0..=100.0, pct)
                .length(Fill)
                .girth(6)
                .style(theme::studio_progress_bar(theme::p().accent)),
        ]
        .spacing(6)
        .into()
    } else {
        let color = match progress.phase {
            EngineInstallPhase::Completed => theme::SUCCESS,
            EngineInstallPhase::Failed => theme::DANGER,
            _ => theme::p().text_secondary,
        };
        wrapped(summary).size(12).color(color).into()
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
