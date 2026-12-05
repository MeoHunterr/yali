use iced::font::{self, Font};
use iced::widget::{
    button, checkbox, column, container, pick_list, row, scrollable, space, text, text_input,
};
use iced::{Center, Element, Fill};
use yali_core::BackendKind;

use crate::message::{ActiveView, RemoteBackendOption, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::model_cards::render_registered_models;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let header = render_header();
    let mut content = column![
        render_local_gguf_section(state),
        render_remote_endpoint_section(state),
        render_registered_models(state),
    ]
    .spacing(theme::SPACE_LG)
    .padding(theme::SPACE_LG)
    .width(Fill);

    if let Some(banner) = render_feedback_banner(state) {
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
            text("Models & Inference Backends")
                .size(15)
                .font(bold_font)
                .color(theme::TEXT_PRIMARY),
            space::horizontal(),
            button(text("Refresh Hardware").size(12))
                .padding([5, 10])
                .style(theme::subtle_button)
                .on_press(UiMessage::ProbeHardware),
            button(text("← Back to Chat").size(12))
                .padding([5, 12])
                .style(theme::primary_button)
                .on_press(UiMessage::SwitchView(ActiveView::Chat)),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
    )
    .width(Fill)
    .padding([10, 16])
    .style(theme::header_bar)
    .into()
}

fn render_feedback_banner(state: &AppState) -> Option<Element<'_, UiMessage>> {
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

fn render_local_gguf_section(state: &AppState) -> Element<'_, UiMessage> {
    let bin_row = render_llama_binary_row(state);
    let gguf_row = row![
        text_input("/absolute/path/to/model.gguf", &state.gguf_path_input)
            .on_input(UiMessage::GgufPathInputChanged)
            .on_submit(UiMessage::RegisterGgufModel)
            .size(13)
            .padding([6, 10])
            .style(theme::studio_text_input),
        text_input("Display name (optional)", &state.gguf_name_input)
            .on_input(UiMessage::GgufNameInputChanged)
            .width(210)
            .size(13)
            .padding([6, 10])
            .style(theme::studio_text_input),
    ]
    .spacing(theme::SPACE_SM);

    let controls_row = row![
        checkbox(state.gguf_supports_reasoning)
            .label("Reasoning / <think> support")
            .size(14)
            .text_size(12.5)
            .on_toggle(UiMessage::GgufReasoningToggled),
        space::horizontal(),
        button(text("Register Local GGUF").size(12.5))
            .padding([7, 14])
            .style(theme::primary_button)
            .on_press(UiMessage::RegisterGgufModel),
    ]
    .align_y(Center);

    container(
        column![
            text("Local GGUF & llama-server")
                .size(14)
                .color(theme::TEXT_PRIMARY),
            bin_row,
            gguf_row,
            controls_row,
        ]
        .spacing(theme::SPACE_SM),
    )
    .width(Fill)
    .padding(theme::SPACE_MD)
    .style(theme::surface_card)
    .into()
}

fn render_llama_binary_row(state: &AppState) -> Element<'_, UiMessage> {
    row![
        text("llama-server binary:")
            .size(12.5)
            .color(theme::TEXT_SECONDARY),
        text_input("llama-server", &state.llama_binary_input)
            .on_input(UiMessage::LlamaBinaryInputChanged)
            .on_submit(UiMessage::SaveLlamaBinaryPath)
            .size(13)
            .padding([6, 10])
            .style(theme::studio_text_input),
        button(text("Save Binary").size(12))
            .padding([6, 12])
            .style(theme::subtle_button)
            .on_press(UiMessage::SaveLlamaBinaryPath),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center)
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

    let extra_row = render_remote_credentials_row(state);
    let action_row = row![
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
            extra_row,
            action_row,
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
