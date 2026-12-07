use iced::widget::{column, container, row, text};
use iced::{Center, Color, Element, Fill};

use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::engine_card::runtime_status;
use crate::views::resources::system_resources_card;
use crate::views::widgets::{card, dot, wrapped};

pub(crate) fn view(state: &AppState) -> Element<'_, UiMessage> {
    column![system_resources_card(state), diagnostics_card(state)]
        .spacing(theme::GRID_GAP)
        .into()
}

fn diagnostics_card(state: &AppState) -> Element<'_, UiMessage> {
    let (engine, engine_tint) = runtime_status(state);
    let (ttl_text, ttl_tint) = if state.settings.idle_ttl_enabled {
        (
            format!(
                "Auto-evict after {} min idle",
                state.settings.idle_ttl_minutes
            ),
            theme::p().accent,
        )
    } else {
        ("Idle eviction off".to_owned(), theme::p().text_muted)
    };
    let threads_text = state
        .settings
        .cpu_threads
        .map_or_else(|| "Auto".to_owned(), |n| format!("{n} threads"));
    let (server_text, server_tint) = if state.server.status.running {
        (
            format!("Listening on 127.0.0.1:{}", state.server.status.port),
            theme::SUCCESS,
        )
    } else if state.settings.auto_start_api_server {
        (
            format!("Auto-start on :{}", state.settings.api_server_port),
            theme::p().accent,
        )
    } else {
        ("Stopped".to_owned(), theme::p().text_muted)
    };
    let (token, token_tint) = if state.hub.hf_token_configured {
        ("Token configured", theme::SUCCESS)
    } else {
        ("Anonymous access", theme::p().text_muted)
    };

    card(
        "Runtime Diagnostics",
        None,
        column![
            status_line("Inference engine", engine.to_owned(), engine_tint),
            status_line("Idle VRAM TTL", ttl_text, ttl_tint),
            status_line(
                "Guardrail & threads",
                format!(
                    "{} · {threads_text}",
                    state.settings.memory_guardrail.label()
                ),
                theme::p().text_secondary,
            ),
            status_line("Local API server", server_text, server_tint),
            status_line("Hugging Face Hub", token.to_owned(), token_tint),
        ]
        .spacing(theme::SPACE_MD),
    )
}

fn status_line<'a>(label: &'a str, value: String, tint: Color) -> Element<'a, UiMessage> {
    let pal = theme::p();
    column![
        text(label).size(11).color(pal.text_muted),
        row![
            dot(tint),
            container(wrapped(value).size(12).color(pal.text_secondary)).width(Fill)
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
    ]
    .spacing(4)
    .width(Fill)
    .into()
}
