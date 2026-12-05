use iced::widget::{checkbox, column, pick_list, row, scrollable, space, text, text_input};
use iced::{Center, Element, Fill};
use yali_core::BackendKind;

use crate::icons::Icon;
use crate::message::{FilePickerTarget, RemoteBackendOption, UiMessage, format_bytes_gib};
use crate::state::AppState;
use crate::theme;
use crate::views::engine_card;
use crate::views::widgets::{
    Tone, hairline_h, icon_label_button, section_label, tag, text_button, view_header,
};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let content = column![
        section("INFERENCE ENGINE", engine_card::settings_card(state)),
        hairline_h(),
        section("LOCAL RUNTIME", runtime_section(state)),
        hairline_h(),
        section("HUGGING FACE & STORAGE", hub_section(state)),
        hairline_h(),
        section("REMOTE ENDPOINTS", remote_section(state)),
        hairline_h(),
        section("HARDWARE", hardware_section(state)),
    ]
    .spacing(theme::SPACE_XL)
    .padding([theme::SPACE_LG, theme::SPACE_XL])
    .max_width(880)
    .width(Fill);

    column![
        view_header(
            "Settings",
            None,
            icon_label_button(
                Icon::Refresh,
                "Re-probe hardware",
                Tone::Subtle,
                Some(UiMessage::ProbeHardware),
            ),
        ),
        scrollable(content)
            .height(Fill)
            .style(theme::studio_scrollable),
    ]
    .width(Fill)
    .height(Fill)
    .into()
}

fn section<'a>(label: &'a str, body: Element<'a, UiMessage>) -> Element<'a, UiMessage> {
    column![section_label(label), body]
        .spacing(theme::SPACE_MD)
        .width(Fill)
        .into()
}

fn studio_input<'a>(
    placeholder: &'a str,
    value: &'a str,
    on_input: fn(String) -> UiMessage,
) -> text_input::TextInput<'a, UiMessage> {
    text_input(placeholder, value)
        .on_input(on_input)
        .size(12.5)
        .padding([7, 10])
        .style(theme::studio_text_input)
}

fn runtime_section(state: &AppState) -> Element<'_, UiMessage> {
    row![
        studio_input(
            "Path to llama-server binary (or use the installer above)",
            &state.llama_binary_input,
            UiMessage::LlamaBinaryInputChanged,
        )
        .on_submit(UiMessage::SaveLlamaBinaryPath),
        icon_label_button(
            Icon::Folder,
            "Browse…",
            Tone::Subtle,
            Some(UiMessage::OpenFilePicker(FilePickerTarget::LlamaBinary)),
        ),
        text_button("Save", Tone::Primary, Some(UiMessage::SaveLlamaBinaryPath)),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center)
    .into()
}

fn hub_section(state: &AppState) -> Element<'_, UiMessage> {
    let (badge_label, badge_color) = if state.hub.hf_token_configured {
        ("Token configured", theme::SUCCESS)
    } else {
        ("No token", theme::TEXT_MUTED)
    };
    column![
        row![
            text("Access token for gated repositories (stored locally)")
                .size(12)
                .color(theme::TEXT_SECONDARY),
            space::horizontal(),
            tag(badge_label, badge_color),
        ]
        .align_y(Center),
        row![
            studio_input(
                "hf_…",
                &state.hf_token_input,
                UiMessage::HfTokenInputChanged
            )
            .on_submit(UiMessage::SaveHubSettings)
            .secure(true),
            text_button("Clear", Tone::Ghost, Some(UiMessage::ClearHfToken)),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
        text("Default models directory")
            .size(12)
            .color(theme::TEXT_SECONDARY),
        row![
            studio_input(
                "/absolute/path/to/models",
                &state.default_models_dir_input,
                UiMessage::DefaultModelsDirInputChanged,
            )
            .on_submit(UiMessage::SaveHubSettings),
            icon_label_button(
                Icon::Folder,
                "Browse…",
                Tone::Subtle,
                Some(UiMessage::OpenFilePicker(FilePickerTarget::ModelsDirectory)),
            ),
            text_button("Save", Tone::Primary, Some(UiMessage::SaveHubSettings)),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
    ]
    .spacing(theme::SPACE_SM)
    .into()
}

fn remote_section(state: &AppState) -> Element<'_, UiMessage> {
    let kind_picker = pick_list(
        RemoteBackendOption::ALL,
        Some(state.remote_backend_input),
        UiMessage::RemoteBackendSelected,
    )
    .text_size(12.5)
    .padding([7, 10])
    .style(theme::studio_pick_list);

    let mut creds = row![studio_input(
        "Explicit model ID (optional, e.g. qwen2.5:7b)",
        &state.remote_model_id_input,
        UiMessage::RemoteModelIdInputChanged,
    )]
    .spacing(theme::SPACE_SM)
    .align_y(Center);
    if state.remote_backend_input.0 == BackendKind::OpenAiCompatible {
        creds = creds.push(
            studio_input(
                "Bearer API key (optional)",
                &state.remote_api_key_input,
                UiMessage::RemoteApiKeyInputChanged,
            )
            .secure(true),
        );
    }

    column![
        row![
            kind_picker,
            studio_input(
                "http://127.0.0.1:11434",
                &state.remote_url_input,
                UiMessage::RemoteUrlInputChanged,
            ),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
        creds,
        remote_actions(state),
    ]
    .spacing(theme::SPACE_SM)
    .into()
}

fn remote_actions(state: &AppState) -> Element<'_, UiMessage> {
    row![
        checkbox(state.studio.remote_supports_vision)
            .label("Vision / image input")
            .size(15)
            .text_size(12.5)
            .on_toggle(UiMessage::RemoteVisionToggled),
        space::horizontal(),
        icon_label_button(
            Icon::Refresh,
            "Sync models",
            Tone::Subtle,
            Some(UiMessage::RefreshBackendModels(
                state.remote_backend_input.0
            )),
        ),
        text_button(
            "Save & sync",
            Tone::Primary,
            Some(UiMessage::SaveRemoteEndpoint)
        ),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center)
    .into()
}

fn hardware_section(state: &AppState) -> Element<'_, UiMessage> {
    let summary = match &state.hardware {
        None => "Probing host memory and GPU devices…".to_owned(),
        Some(hw) => format!(
            "{} CPU cores · RAM {} free of {} · VRAM {} free of {}",
            hw.cpu_cores,
            format_bytes_gib(hw.available_system_ram_bytes),
            format_bytes_gib(hw.total_system_ram_bytes),
            format_bytes_gib(hw.free_vram_bytes()),
            format_bytes_gib(hw.total_vram_bytes()),
        ),
    };
    let gpus = state.hardware.as_ref().map_or_else(Vec::new, |hw| {
        hw.gpus
            .iter()
            .map(|gpu| {
                text!(
                    "GPU {} · {} · {} VRAM",
                    gpu.index,
                    gpu.name,
                    format_bytes_gib(gpu.total_vram_bytes)
                )
                .size(12)
                .color(theme::TEXT_SECONDARY)
                .into()
            })
            .collect()
    });
    column![
        text(summary).size(12.5).color(theme::TEXT_PRIMARY),
        column(gpus).spacing(4)
    ]
    .spacing(theme::SPACE_SM)
    .into()
}
