use iced::widget::{checkbox, column, container, row, scrollable, space, text, text_input};
use iced::{Center, Color, Element, Fill, Font, Length};
use yali_core::ApiRequestLog;

use crate::icons::Icon;
use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{
    Tone, dot, empty_state, hairline_h, icon_button, icon_label_button, labeled_field,
    section_label, view_header,
};

const LOG_COLUMNS: [(&str, f32); 7] = [
    ("TIME", 104.0),
    ("METHOD", 64.0),
    ("PATH", 0.0),
    ("MODEL", 180.0),
    ("STATUS", 56.0),
    ("LATENCY", 72.0),
    ("TOK/S", 64.0),
];

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let running = state.server.status.running;
    let toggle = if running {
        icon_label_button(
            Icon::StopSquare,
            "Stop server",
            Tone::Danger,
            Some(UiMessage::ToggleApiServer),
        )
    } else {
        icon_label_button(
            Icon::Play,
            "Start server",
            Tone::Primary,
            Some(UiMessage::ToggleApiServer),
        )
    };
    let subtitle = if running {
        format!("Running on 127.0.0.1:{}", state.server.status.port)
    } else {
        "Stopped".to_owned()
    };
    let body = scrollable(
        column![endpoint_section(state), hairline_h(), request_log(state)]
            .spacing(theme::SPACE_XL)
            .padding([theme::SPACE_LG, theme::SPACE_XL])
            .width(Fill),
    )
    .height(Fill)
    .style(theme::studio_scrollable);

    column![view_header("Model Server", Some(subtitle), toggle), body]
        .width(Fill)
        .height(Fill)
        .into()
}

fn endpoint_section(state: &AppState) -> Element<'_, UiMessage> {
    let copied = state.server.copied_endpoint;
    let tint = if state.server.status.running {
        theme::SUCCESS
    } else {
        theme::TEXT_MUTED
    };
    let endpoint = container(
        row![
            dot(tint),
            text(state.server.endpoint_url())
                .size(13)
                .font(Font::MONOSPACE)
                .color(theme::TEXT_PRIMARY),
            space::horizontal(),
            icon_button(
                if copied { Icon::Check } else { Icon::Copy },
                if copied { "Copied" } else { "Copy base URL" },
                Some(UiMessage::CopyServerEndpoint),
            ),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
    )
    .padding(theme::pad(4.0, 4.0, 4.0, 12.0))
    .style(theme::code_shell);

    column![
        section_label("OPENAI-COMPATIBLE ENDPOINT"),
        text("GET /health · GET /v1/models · POST /v1/chat/completions (SSE & JSON). GGUF models start on demand.")
            .size(12)
            .color(theme::TEXT_MUTED),
        endpoint,
        config_row(state),
    ]
    .spacing(theme::SPACE_MD)
    .into()
}

fn config_row(state: &AppState) -> Element<'_, UiMessage> {
    row![
        labeled_field(
            "Port",
            text_input("11435", &state.server.port_input)
                .on_input(UiMessage::ServerPortInputChanged)
                .size(12.5)
                .padding([7, 10])
                .style(theme::studio_text_input),
        ),
        labeled_field(
            "Bearer API key (optional)",
            text_input("sk-local-…", &state.server.api_key_input)
                .on_input(UiMessage::ServerApiKeyInputChanged)
                .secure(true)
                .size(12.5)
                .padding([7, 10])
                .style(theme::studio_text_input),
        ),
        column![
            space::vertical().height(18),
            checkbox(state.server.enable_cors)
                .label("Allow CORS (*)")
                .size(15)
                .text_size(12.5)
                .on_toggle(UiMessage::ServerCorsToggled),
        ]
        .width(Length::Shrink),
    ]
    .spacing(theme::SPACE_LG)
    .align_y(Center)
    .into()
}

fn log_cell<'a>(
    content: impl text::IntoFragment<'a>,
    width: f32,
    color: Color,
) -> Element<'a, UiMessage> {
    let length = if width > 0.0 {
        Length::Fixed(width)
    } else {
        Length::Fill
    };
    container(
        text(content)
            .size(11.5)
            .font(Font::MONOSPACE)
            .color(color)
            .wrapping(text::Wrapping::None),
    )
    .width(length)
    .clip(true)
    .into()
}

fn request_log(state: &AppState) -> Element<'_, UiMessage> {
    let count = state.server.logs.len();
    let header = row![
        section_label("LIVE REQUEST LOG"),
        text(count.to_string()).size(11).color(theme::TEXT_MUTED),
        space::horizontal(),
        icon_label_button(
            Icon::Trash,
            "Clear",
            Tone::Ghost,
            (count > 0).then_some(UiMessage::ClearServerLogs),
        ),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    if state.server.logs.is_empty() {
        return column![
            header,
            empty_state(
                Icon::Server,
                "No requests yet",
                "Start the server and point any OpenAI SDK or tool at the base URL above.",
            ),
        ]
        .into();
    }

    let columns = row(LOG_COLUMNS
        .iter()
        .map(|(label, width)| log_cell(*label, *width, theme::TEXT_MUTED)))
    .spacing(theme::SPACE_MD)
    .padding([6, 8]);
    let mut table = column![columns, hairline_h()].width(Fill);
    for entry in &state.server.logs {
        table = table.push(log_row(entry));
    }
    column![header, table].spacing(theme::SPACE_SM).into()
}

fn log_row(entry: &ApiRequestLog) -> Element<'_, UiMessage> {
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
            theme::TEXT_MUTED
        ),
        log_cell(entry.method.as_str(), widths[1], theme::ACCENT_HOVER),
        log_cell(entry.path.as_str(), widths[2], theme::TEXT_PRIMARY),
        log_cell(
            entry.model.as_deref().unwrap_or("—"),
            widths[3],
            theme::TEXT_SECONDARY
        ),
        log_cell(entry.status.to_string(), widths[4], status_color),
        log_cell(
            format!("{} ms", entry.latency_ms),
            widths[5],
            theme::TEXT_SECONDARY
        ),
        log_cell(tps, widths[6], theme::TEXT_SECONDARY),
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
