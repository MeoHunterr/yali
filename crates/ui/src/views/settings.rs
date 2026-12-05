use iced::font::{self, Font};
use iced::widget::{
    button, checkbox, column, container, pick_list, row, scrollable, space, text, text_input,
};
use iced::{Center, Element, Fill};
use yali_core::BackendKind;

use crate::message::{RemoteBackendOption, UiMessage, format_bytes_gib};
use crate::state::AppState;
use crate::theme;
use crate::views::engine_card;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let header = render_header();
    let mut content = column![
        engine_card::settings_card(state),
        render_llama_runtime_section(state),
        render_hub_settings_section(state),
        render_remote_endpoint_section(state),
        render_hardware_section(state),
    ]
    .spacing(theme::SPACE_LG)
    .padding(theme::SPACE_LG)
    .width(Fill);

    if let Some(banner) = render_banner(state) {
        content = column![banner, content]
            .spacing(theme::SPACE_SM)
            .width(Fill);
    }

    column![
        header,
        scrollable(content)
            .width(Fill)
            .height(Fill)
            .style(theme::studio_scrollable),
    ]
    .width(Fill)
    .height(Fill)
    .into()
}

fn render_header() -> Element<'static, UiMessage> {
    let bold_font = Font {
        weight: font::Weight::Semibold,
        ..Font::default()
    };
    container(
        row![
            text("Settings")
                .size(15)
                .font(bold_font)
                .color(theme::TEXT_PRIMARY),
            space::horizontal(),
            button(text("Re-probe Hardware").size(12))
                .padding([5, 10])
                .style(theme::subtle_button)
                .on_press(UiMessage::ProbeHardware),
        ]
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

fn render_hub_settings_section(state: &AppState) -> Element<'_, UiMessage> {
    let (badge_label, badge_color) = if state.hub.hf_token_configured {
        ("Token Configured", theme::SUCCESS)
    } else {
        ("No Token", theme::TEXT_MUTED)
    };
    let token_row = render_hf_token_row(state);
    let dir_row = row![
        text_input(
            "/absolute/path/to/default/models",
            &state.default_models_dir_input,
        )
        .on_input(UiMessage::DefaultModelsDirInputChanged)
        .on_submit(UiMessage::SaveHubSettings)
        .size(13)
        .padding([7, 10])
        .style(theme::studio_text_input),
        button(text("Save Hub Settings").size(12.5))
            .padding([7, 14])
            .style(theme::primary_button)
            .on_press(UiMessage::SaveHubSettings),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    container(
        column![
            row![
                text("Hugging Face Hub & Storage")
                    .size(14)
                    .color(theme::TEXT_PRIMARY),
                space::horizontal(),
                container(text(badge_label).size(11))
                    .padding([2, 8])
                    .style(theme::pill_badge(badge_color)),
            ]
            .align_y(Center),
            text("Access Token (optional, stored locally for gated Llama/Gemma repos)")
                .size(12)
                .color(theme::TEXT_SECONDARY),
            token_row,
            text("Default Models Directory")
                .size(12)
                .color(theme::TEXT_SECONDARY),
            dir_row,
        ]
        .spacing(theme::SPACE_SM),
    )
    .width(Fill)
    .padding(theme::SPACE_MD)
    .style(theme::surface_card)
    .into()
}

fn render_hf_token_row(state: &AppState) -> Element<'_, UiMessage> {
    row![
        text_input(
            "Hugging Face Access Token (hf_... for gated models)",
            &state.hf_token_input,
        )
        .on_input(UiMessage::HfTokenInputChanged)
        .on_submit(UiMessage::SaveHubSettings)
        .secure(true)
        .size(13)
        .padding([7, 10])
        .style(theme::studio_text_input),
        button(text("Clear").size(12))
            .padding([7, 12])
            .style(theme::subtle_button)
            .on_press(UiMessage::ClearHfToken),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center)
    .into()
}

fn render_llama_runtime_section(state: &AppState) -> Element<'_, UiMessage> {
    let bin_row = row![
        text_input("llama-server", &state.llama_binary_input)
            .on_input(UiMessage::LlamaBinaryInputChanged)
            .on_submit(UiMessage::SaveLlamaBinaryPath)
            .size(13)
            .padding([7, 10])
            .style(theme::studio_text_input),
        button(text("Save Binary").size(12))
            .padding([7, 12])
            .style(theme::subtle_button)
            .on_press(UiMessage::SaveLlamaBinaryPath),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    container(
        column![
            text("Local Inference Runtime (llama-server)")
                .size(14)
                .color(theme::TEXT_PRIMARY),
            bin_row,
        ]
        .spacing(theme::SPACE_SM),
    )
    .width(Fill)
    .padding(theme::SPACE_MD)
    .style(theme::surface_card)
    .into()
}

fn render_remote_endpoint_section(state: &AppState) -> Element<'_, UiMessage> {
    let kind_picker = pick_list(
        RemoteBackendOption::ALL,
        Some(state.remote_backend_input),
        UiMessage::RemoteBackendSelected,
    )
    .text_size(13)
    .padding([6, 10])
    .style(theme::studio_pick_list);

    let url_input = text_input("http://127.0.0.1:11434", &state.remote_url_input)
        .on_input(UiMessage::RemoteUrlInputChanged)
        .size(13)
        .padding([6, 10])
        .style(theme::studio_text_input);

    let creds_row = render_remote_credentials_row(state);
    let actions = row![
        checkbox(state.studio.remote_supports_vision)
            .label("Vision / image input support")
            .size(14)
            .text_size(12.5)
            .on_toggle(UiMessage::RemoteVisionToggled),
        space::horizontal(),
        button(text("Sync Models").size(12))
            .padding([6, 12])
            .style(theme::subtle_button)
            .on_press(UiMessage::RefreshBackendModels(
                state.remote_backend_input.0,
            )),
        button(text("Save & Sync Endpoint").size(12.5))
            .padding([7, 14])
            .style(theme::primary_button)
            .on_press(UiMessage::SaveRemoteEndpoint),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    container(
        column![
            text("Ollama & OpenAI-Compatible Endpoints")
                .size(14)
                .color(theme::TEXT_PRIMARY),
            row![kind_picker, url_input]
                .spacing(theme::SPACE_SM)
                .align_y(Center),
            creds_row,
            actions,
        ]
        .spacing(theme::SPACE_SM),
    )
    .width(Fill)
    .padding(theme::SPACE_MD)
    .style(theme::surface_card)
    .into()
}

fn render_remote_credentials_row(state: &AppState) -> Element<'_, UiMessage> {
    let model_input = text_input(
        "Explicit model ID (optional, e.g. qwen2.5:7b)",
        &state.remote_model_id_input,
    )
    .on_input(UiMessage::RemoteModelIdInputChanged)
    .size(13)
    .padding([6, 10])
    .style(theme::studio_text_input);

    if state.remote_backend_input.0 == BackendKind::OpenAiCompatible {
        let key_input = text_input("Bearer API Key (optional)", &state.remote_api_key_input)
            .on_input(UiMessage::RemoteApiKeyInputChanged)
            .secure(true)
            .size(13)
            .padding([6, 10])
            .style(theme::studio_text_input);
        row![model_input, key_input]
            .spacing(theme::SPACE_SM)
            .align_y(Center)
            .into()
    } else {
        row![model_input].align_y(Center).into()
    }
}

fn render_hardware_section(state: &AppState) -> Element<'_, UiMessage> {
    let summary = match &state.hardware {
        None => "Probing host memory and GPU devices…".to_owned(),
        Some(hw) => format!(
            "CPU Cores: {} · System RAM: {} free / {} · GPU VRAM: {} free / {}",
            hw.cpu_cores,
            format_bytes_gib(hw.available_system_ram_bytes),
            format_bytes_gib(hw.total_system_ram_bytes),
            format_bytes_gib(hw.free_vram_bytes()),
            format_bytes_gib(hw.total_vram_bytes()),
        ),
    };
    container(
        column![
            text("Detected Hardware")
                .size(14)
                .color(theme::TEXT_PRIMARY),
            text(summary).size(12.5).color(theme::TEXT_SECONDARY),
        ]
        .spacing(theme::SPACE_XS),
    )
    .width(Fill)
    .padding(theme::SPACE_MD)
    .style(theme::surface_card)
    .into()
}
