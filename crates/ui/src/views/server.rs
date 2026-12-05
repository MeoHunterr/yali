use iced::font::{self, Font};
use iced::widget::{
    button, checkbox, column, container, row, rule, scrollable, space, text, text_input,
};
use iced::{Center, Element, Fill};
use yali_core::ApiRequestLog;

use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::engine_card;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let header = render_header(state);
    let body = scrollable(
        column![render_config_card(state), render_request_logs_card(state),]
            .spacing(theme::SPACE_LG)
            .padding(theme::SPACE_LG)
            .width(Fill),
    )
    .width(Fill)
    .height(Fill)
    .style(theme::studio_scrollable);

    let mut top = column![header].width(Fill);
    if let Some(onboarding) = engine_card::onboarding_banner(state) {
        top = top.push(onboarding);
    }
    if let Some(banner) = render_banner(state) {
        top = top.push(banner);
    }
    top.push(body).height(Fill).into()
}

fn render_header(state: &AppState) -> Element<'_, UiMessage> {
    let bold_font = Font {
        weight: font::Weight::Semibold,
        ..Font::default()
    };
    let (badge_text, badge_color) = if state.server.status.running {
        (
            format!("● Running · 127.0.0.1:{}", state.server.status.port),
            theme::SUCCESS,
        )
    } else {
        ("○ Stopped".to_owned(), theme::TEXT_MUTED)
    };
    let toggle_btn = if state.server.status.running {
        button(text("Stop Server").size(12.5))
            .padding([6, 14])
            .style(theme::danger_button)
            .on_press(UiMessage::ToggleApiServer)
    } else {
        button(text("Start Server").size(12.5))
            .padding([6, 14])
            .style(theme::primary_button)
            .on_press(UiMessage::ToggleApiServer)
    };

    container(
        row![
            text("Model Server")
                .size(15)
                .font(bold_font)
                .color(theme::TEXT_PRIMARY),
            container(text(badge_text).size(11.5))
                .padding([3, 10])
                .style(theme::pill_badge(badge_color)),
            space::horizontal(),
            toggle_btn,
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
    )
    .width(Fill)
    .padding([10, 16])
    .style(theme::header_bar)
    .into()
}

fn render_banner(state: &AppState) -> Option<Element<'_, UiMessage>> {
    let (msg, is_err) = if let Some(err) = &state.error_banner {
        (err.as_str(), true)
    } else if let Some(note) = &state.status_notice {
        (note.as_str(), false)
    } else {
        return None;
    };
    let fg = if is_err {
        theme::TEXT_PRIMARY
    } else {
        theme::SUCCESS
    };
    let bar = container(
        row![
            text(msg).size(12).color(fg),
            space::horizontal(),
            button(text("Dismiss").size(11))
                .padding([3, 8])
                .style(theme::ghost_button)
                .on_press(UiMessage::DismissBanner),
        ]
        .align_y(Center),
    )
    .width(Fill)
    .padding([8, 16]);
    Some(if is_err {
        bar.style(theme::error_banner_box).into()
    } else {
        bar.style(theme::surface_card).into()
    })
}

fn render_config_card(state: &AppState) -> Element<'_, UiMessage> {
    let endpoint = state.server.endpoint_url();
    let copy_label = if state.server.copied_endpoint {
        "Copied ✓"
    } else {
        "Copy URL"
    };
    let endpoint_row = container(
        row![
            text("OpenAI Base URL:")
                .size(12)
                .color(theme::TEXT_SECONDARY),
            text(endpoint)
                .size(13)
                .font(Font::MONOSPACE)
                .color(theme::ACCENT),
            space::horizontal(),
            button(text(copy_label).size(11.5))
                .padding([4, 10])
                .style(theme::subtle_button)
                .on_press(UiMessage::CopyServerEndpoint),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
    )
    .width(Fill)
    .padding([8, 12])
    .style(theme::code_shell);

    let controls_row = render_controls_row(state);
    container(
        column![
            text("Local OpenAI-Compatible API Endpoint")
                .size(14)
                .color(theme::TEXT_PRIMARY),
            text("Routes: GET /health · GET /v1/models · POST /v1/chat/completions (SSE & JSON, auto-starts GGUF on demand)")
                .size(12)
                .color(theme::TEXT_SECONDARY),
            endpoint_row,
            controls_row,
        ]
        .spacing(theme::SPACE_SM),
    )
    .width(Fill)
    .padding(theme::SPACE_MD)
    .style(theme::surface_card)
    .into()
}

fn render_controls_row(state: &AppState) -> Element<'_, UiMessage> {
    let running = state.server.status.running;
    let port_box = text_input("11435", &state.server.port_input)
        .on_input(UiMessage::ServerPortInputChanged)
        .width(100)
        .size(13)
        .padding([6, 10])
        .style(theme::studio_text_input);

    let key_box = text_input("Bearer API Key (optional)", &state.server.api_key_input)
        .on_input(UiMessage::ServerApiKeyInputChanged)
        .secure(true)
        .size(13)
        .padding([6, 10])
        .style(theme::studio_text_input);

    let cors_toggle = checkbox(state.server.enable_cors)
        .label("CORS (*)")
        .size(14)
        .text_size(12.5)
        .on_toggle(UiMessage::ServerCorsToggled);

    let action_btn = if running {
        button(text("Stop").size(12.5))
            .padding([7, 16])
            .style(theme::danger_button)
            .on_press(UiMessage::ToggleApiServer)
    } else {
        button(text("Start").size(12.5))
            .padding([7, 16])
            .style(theme::primary_button)
            .on_press(UiMessage::ToggleApiServer)
    };

    row![
        text("Port:").size(12.5).color(theme::TEXT_SECONDARY),
        port_box,
        key_box,
        cors_toggle,
        action_btn,
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center)
    .into()
}

fn render_request_logs_card(state: &AppState) -> Element<'_, UiMessage> {
    let count = state.server.logs.len();
    let header = row![
        text!("Live Request Log ({count})")
            .size(14)
            .color(theme::TEXT_PRIMARY),
        space::horizontal(),
        button(text("Clear Logs").size(11.5))
            .padding([4, 10])
            .style(theme::subtle_button)
            .on_press_maybe((count > 0).then_some(UiMessage::ClearServerLogs)),
    ]
    .align_y(Center);

    let body: Element<'_, UiMessage> = if state.server.logs.is_empty() {
        container(
            text("No API requests recorded yet. Start the server and point any OpenAI SDK or tool to 127.0.0.1.")
                .size(12.5)
                .color(theme::TEXT_MUTED),
        )
        .padding([18, 8])
        .into()
    } else {
        let rows = state.server.logs.iter().map(render_log_row);
        column(rows).spacing(6).width(Fill).into()
    };

    container(column![header, rule::horizontal(1), body].spacing(theme::SPACE_SM))
        .width(Fill)
        .padding(theme::SPACE_MD)
        .style(theme::surface_card)
        .into()
}

fn render_log_row(entry: &ApiRequestLog) -> Element<'_, UiMessage> {
    let ts = format_hms_millis(entry.timestamp_unix_ms);
    let status_color = if (200..300).contains(&entry.status) {
        theme::SUCCESS
    } else if (400..500).contains(&entry.status) {
        theme::WARNING
    } else {
        theme::DANGER
    };
    let model_label = entry.model.as_deref().unwrap_or("—");
    let tps_label = match entry.tokens_per_second {
        Some(tps) if tps > 0.0 => format!("{tps:.1} tok/s"),
        _ => "—".to_owned(),
    };

    container(
        row![
            text(ts)
                .size(11.5)
                .font(Font::MONOSPACE)
                .color(theme::TEXT_MUTED),
            container(text(&entry.method).size(11).font(Font::MONOSPACE))
                .padding([1, 6])
                .style(theme::pill_badge(theme::ACCENT)),
            text(&entry.path)
                .size(12)
                .font(Font::MONOSPACE)
                .color(theme::TEXT_PRIMARY),
            text(model_label)
                .size(12)
                .font(Font::MONOSPACE)
                .color(theme::TEXT_SECONDARY),
            space::horizontal(),
            container(text!("{}", entry.status).size(11).font(Font::MONOSPACE))
                .padding([1, 7])
                .style(theme::pill_badge(status_color)),
            text!("{} ms", entry.latency_ms)
                .size(11.5)
                .font(Font::MONOSPACE)
                .color(theme::TEXT_SECONDARY),
            text(tps_label)
                .size(11.5)
                .font(Font::MONOSPACE)
                .color(theme::SUCCESS),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
    )
    .width(Fill)
    .padding([6, 10])
    .style(theme::code_shell)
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
