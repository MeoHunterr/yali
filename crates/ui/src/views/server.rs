use iced::widget::{checkbox, column, container, row, scrollable, text, text_input};
use iced::{Center, Color, Element, Fill, Font, Length};
use yali_core::ApiRequestLog;

use crate::icons::Icon;
use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::resources::system_resources_card;
use crate::views::server_kit::quick_start_snippets_card;
use crate::views::widgets::{
    Tone, card, count_pill, dot, empty_state, hairline_h, icon_button, icon_label_button,
    labeled_field, page_header, scroll_page, single_line, split_row, status_pill, tag, text_button,
    two_column, wrapped,
};

const LOG_COLUMNS: [(&str, Length); 7] = [
    ("TIME", Length::Fixed(82.0)),
    ("METHOD", Length::Fixed(48.0)),
    ("PATH", Length::FillPortion(3)),
    ("MODEL", Length::FillPortion(2)),
    ("STATUS", Length::Fixed(46.0)),
    ("LATENCY", Length::Fixed(62.0)),
    ("TOK/S", Length::Fixed(46.0)),
];
const ROUTES: [&str; 3] = ["GET /health", "GET /v1/models", "POST /v1/chat/completions"];
const LOG_MAX_HEIGHT: f32 = 360.0;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let running = state.server.status.running;
    let (status, toggle) = if running {
        (
            status_pill("Running", theme::SUCCESS),
            icon_label_button(
                Icon::StopSquare,
                "Stop server",
                Tone::Danger,
                Some(UiMessage::ToggleApiServer),
            ),
        )
    } else {
        (
            status_pill("Stopped", theme::p().text_muted),
            icon_label_button(
                Icon::Play,
                "Start server",
                Tone::Primary,
                Some(UiMessage::ToggleApiServer),
            ),
        )
    };
    let can_test =
        running && state.preferred_server_model_id().is_some() && !state.server.test_in_flight;
    let test_label = if state.server.test_in_flight {
        "Testing…"
    } else {
        "Send test request"
    };
    let header_actions = row![
        icon_label_button(
            Icon::Sparkles,
            test_label,
            Tone::Subtle,
            can_test.then_some(UiMessage::SendServerTestRequest),
        ),
        toggle,
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    let left = column![
        endpoint_card(state),
        quick_start_snippets_card(state),
        request_log_card(state),
    ]
    .spacing(theme::GRID_GAP);
    let right =
        column![system_resources_card(state), server_info_card(state)].spacing(theme::GRID_GAP);
    scroll_page(
        page_header("Model Server", Some(status), header_actions),
        two_column(left, right, (7, 3)),
    )
}

fn endpoint_card(state: &AppState) -> Element<'_, UiMessage> {
    let pal = theme::p();
    let copied = state.server.copied_endpoint;
    let tint = if state.server.status.running {
        theme::SUCCESS
    } else {
        pal.text_muted
    };
    let routes = row(ROUTES.iter().map(|r| tag(*r, pal.text_secondary)))
        .spacing(6)
        .wrap();
    let url_box = container(split_row(
        row![
            dot(tint),
            single_line(state.server.endpoint_url())
                .size(13)
                .font(Font::MONOSPACE)
                .color(pal.text),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
        icon_button(
            if copied { Icon::Check } else { Icon::Copy },
            if copied { "Copied" } else { "Copy base URL" },
            Some(UiMessage::CopyServerEndpoint),
        ),
    ))
    .padding(theme::pad(5.0, 6.0, 5.0, 14.0))
    .style(theme::recessed_box);

    card(
        "OpenAI-Compatible Endpoint",
        None,
        column![
            routes,
            url_box,
            config_row(state),
            wrapped("Streams SSE and JSON responses. GGUF models start on demand.")
                .size(11.5)
                .color(pal.text_muted),
        ]
        .spacing(theme::SPACE_MD),
    )
}

fn config_row(state: &AppState) -> Element<'_, UiMessage> {
    let has_key = !state.server.api_key_input.trim().is_empty();
    let key_copied = state.server.copied_api_key;
    let key_controls = row![
        text_input("sk-yali-…", &state.server.api_key_input)
            .on_input(UiMessage::ServerApiKeyInputChanged)
            .secure(true)
            .size(12.5)
            .padding([8, 10])
            .style(theme::studio_text_input),
        text_button(
            "Generate",
            Tone::Subtle,
            Some(UiMessage::GenerateServerApiKey),
        ),
        icon_button(
            if key_copied { Icon::Check } else { Icon::Copy },
            if key_copied {
                "Copied API key"
            } else {
                "Copy API key"
            },
            has_key.then_some(UiMessage::CopyServerApiKey),
        ),
    ]
    .spacing(6)
    .align_y(Center);

    row![
        container(labeled_field(
            "Port",
            text_input("11435", &state.server.port_input)
                .on_input(UiMessage::ServerPortInputChanged)
                .size(12.5)
                .padding([8, 10])
                .style(theme::studio_text_input),
        ))
        .width(Length::Fixed(104.0)),
        labeled_field("Bearer API key (optional)", key_controls),
        container(
            checkbox(state.server.enable_cors)
                .label("Allow CORS (*)")
                .size(16)
                .text_size(12.5)
                .style(theme::studio_checkbox)
                .on_toggle(UiMessage::ServerCorsToggled),
        )
        .padding(theme::pad(22.0, 0.0, 0.0, 0.0))
        .width(Length::Shrink),
    ]
    .spacing(theme::SPACE_LG)
    .align_y(Center)
    .into()
}

fn request_log_card(state: &AppState) -> Element<'_, UiMessage> {
    let count = state.server.logs.len();
    let mut trailing = row![].spacing(theme::SPACE_SM).align_y(Center);
    if let Some((ok, summary)) = &state.server.last_test_summary {
        let tint = if *ok { theme::SUCCESS } else { theme::DANGER };
        trailing = trailing.push(status_pill(summary.as_str(), tint));
    }
    trailing = trailing
        .push(count_pill(count.to_string()))
        .push(icon_label_button(
            Icon::Trash,
            "Clear",
            Tone::Ghost,
            (count > 0).then_some(UiMessage::ClearServerLogs),
        ));

    let body: Element<'_, UiMessage> = if state.server.logs.is_empty() {
        empty_state(
            Icon::Server,
            "No requests yet",
            "Start the server and point any OpenAI SDK or tool at the base URL above.",
        )
    } else {
        let columns = row(LOG_COLUMNS
            .iter()
            .map(|(label, width)| log_cell(*label, *width, theme::p().text_muted)))
        .spacing(theme::SPACE_MD)
        .padding([6, 8]);
        let rows = column(state.server.logs.iter().map(log_row)).width(Fill);
        column![
            columns,
            hairline_h(),
            container(scrollable(rows).style(theme::studio_scrollable)).max_height(LOG_MAX_HEIGHT),
        ]
        .into()
    };
    card("Live Request Log", Some(trailing.into()), body)
}

fn server_info_card(state: &AppState) -> Element<'_, UiMessage> {
    let pal = theme::p();
    let status = &state.server.status;
    let model_line = state.active_model().map_or_else(
        || "GGUF models start on demand.".to_owned(),
        |m| format!("Active model: {}", m.display_name),
    );
    let runtime_line = if status.running {
        let auth = if status.require_api_key {
            "Bearer auth enabled"
        } else {
            "No bearer auth"
        };
        let cors = if status.enable_cors {
            "CORS: *"
        } else {
            "CORS disabled"
        };
        format!("Listening on 127.0.0.1:{} · {auth} · {cors}", status.port)
    } else {
        "Server stopped".to_owned()
    };

    let mut body = column![
        text!("{} requests logged", state.server.logs.len())
            .size(12.5)
            .color(pal.text),
        wrapped(model_line).size(12).color(pal.text_secondary),
        wrapped(runtime_line).size(11.5).color(pal.text_muted),
    ]
    .spacing(theme::SPACE_SM);

    if state.server.has_unapplied_changes() {
        body = body.push(
            container(
                wrapped("Restart server to apply changes")
                    .size(11.5)
                    .color(theme::WARNING),
            )
            .padding([4, 8])
            .style(theme::pill(theme::WARNING)),
        );
    }
    card("Server Info", None, body)
}

fn log_cell<'a>(
    content: impl text::IntoFragment<'a>,
    width: Length,
    color: Color,
) -> Element<'a, UiMessage> {
    container(
        single_line(content)
            .size(11.5)
            .font(Font::MONOSPACE)
            .color(color),
    )
    .width(width)
    .clip(true)
    .into()
}

fn log_row(entry: &ApiRequestLog) -> Element<'_, UiMessage> {
    let pal = theme::p();
    let status_color = match entry.status {
        200..=299 => theme::SUCCESS,
        400..=499 => theme::WARNING,
        _ => theme::DANGER,
    };
    let tps = match entry.tokens_per_second {
        Some(tps) if tps > 0.0 => format!("{tps:.1}"),
        _ => "—".to_owned(),
    };
    let widths = LOG_COLUMNS.map(|(_, w)| w);
    row![
        log_cell(
            format_hms_millis(entry.timestamp_unix_ms),
            widths[0],
            pal.text_muted
        ),
        log_cell(entry.method.as_str(), widths[1], pal.accent_hover),
        log_cell(entry.path.as_str(), widths[2], pal.text),
        log_cell(
            entry.model.as_deref().unwrap_or("—"),
            widths[3],
            pal.text_secondary
        ),
        log_cell(entry.status.to_string(), widths[4], status_color),
        log_cell(
            format!("{} ms", entry.latency_ms),
            widths[5],
            pal.text_secondary
        ),
        log_cell(tps, widths[6], pal.text_secondary),
    ]
    .spacing(theme::SPACE_MD)
    .padding([5, 8])
    .into()
}

fn format_hms_millis(unix_ms: i64) -> String {
    let non_neg = unix_ms.max(0) as u64;
    let millis = non_neg % 1000;
    let total_secs = non_neg / 1000;
    let secs = total_secs % 60;
    let mins = (total_secs / 60) % 60;
    let hours = (total_secs / 3600) % 24;
    format!("{hours:02}:{mins:02}:{secs:02}.{millis:03}")
}
