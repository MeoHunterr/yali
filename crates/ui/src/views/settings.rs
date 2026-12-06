use iced::widget::{button, checkbox, column, container, pick_list, row, text, text_input};
use iced::{Center, Color, Element, Fill, Length};
use yali_core::{BackendKind, ThemeMode};

use crate::icons::{Icon, icon};
use crate::message::{FilePickerTarget, RemoteBackendOption, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::engine_card::{runtime_card, runtime_status};
use crate::views::resources::system_resources_card;
use crate::views::widgets::{
    Tone, card, dot, icon_label_button, labeled_field, page_header, scroll_page, single_line,
    split_row, status_pill, text_button, two_column, wrapped,
};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let left = column![
        appearance_card(state),
        runtime_card(state, Some(runtime_extras(state))),
        hub_card(state),
        remote_card(state),
    ]
    .spacing(theme::GRID_GAP);
    let right = column![system_resources_card(state), status_card(state)].spacing(theme::GRID_GAP);
    scroll_page(
        page_header(
            "Settings",
            None,
            icon_label_button(
                Icon::Refresh,
                "Re-probe hardware",
                Tone::Subtle,
                Some(UiMessage::ProbeHardware),
            ),
        ),
        two_column(left, right, (7, 3)),
    )
}

fn studio_input<'a>(
    placeholder: &'a str,
    value: &'a str,
    on_input: fn(String) -> UiMessage,
) -> text_input::TextInput<'a, UiMessage> {
    text_input(placeholder, value)
        .on_input(on_input)
        .size(12.5)
        .padding([8, 10])
        .style(theme::studio_text_input)
}

fn theme_option<'a>(mode: ThemeMode, current: ThemeMode) -> Element<'a, UiMessage> {
    let (kind, label, hint) = match mode {
        ThemeMode::Dark => (Icon::Moon, "Dark", "Default · low-glare graphite"),
        ThemeMode::Light => (Icon::Sun, "Light", "Bright paper surfaces"),
    };
    let is_active = mode == current;
    let pal = theme::p();
    let tint = if is_active {
        pal.accent
    } else {
        pal.text_secondary
    };
    button(
        row![
            icon(kind, theme::ICON_MD, tint),
            column![
                single_line(label).size(13).font(theme::SEMIBOLD),
                single_line(hint).size(11).color(pal.text_muted),
            ]
            .spacing(2),
        ]
        .spacing(theme::SPACE_MD)
        .align_y(Center),
    )
    .width(Fill)
    .padding([10, 14])
    .style(theme::list_item_button(is_active))
    .on_press(UiMessage::SetThemeMode(mode))
    .into()
}

fn appearance_card(state: &AppState) -> Element<'_, UiMessage> {
    card(
        "Appearance",
        None,
        row![
            theme_option(ThemeMode::Dark, state.theme_mode),
            theme_option(ThemeMode::Light, state.theme_mode),
        ]
        .spacing(theme::SPACE_MD),
    )
}

fn runtime_extras(state: &AppState) -> Element<'_, UiMessage> {
    column![
        binary_row(state),
        checkbox(state.settings.auto_load_last_model)
            .label("Auto-load last used model on startup")
            .size(16)
            .text_size(12.5)
            .style(theme::studio_checkbox)
            .on_toggle(UiMessage::SetAutoLoadLastModel),
        column![
            checkbox(state.settings.eject_model_on_exit)
                .label("Automatically eject model when closing app")
                .size(16)
                .text_size(12.5)
                .style(theme::studio_checkbox)
                .on_toggle(UiMessage::SetEjectModelOnExit),
            single_line("Applies on next model load/reload")
                .size(11)
                .color(theme::p().text_muted),
        ]
        .spacing(2),
    ]
    .spacing(theme::SPACE_MD)
    .into()
}

fn binary_row(state: &AppState) -> Element<'_, UiMessage> {
    labeled_field(
        "llama-server binary path",
        split_row(
            studio_input(
                "Path to llama-server (or use the installer above)",
                &state.llama_binary_input,
                UiMessage::LlamaBinaryInputChanged,
            )
            .on_submit(UiMessage::SaveLlamaBinaryPath),
            row![
                icon_label_button(
                    Icon::Folder,
                    "Browse…",
                    Tone::Subtle,
                    Some(UiMessage::OpenFilePicker(FilePickerTarget::LlamaBinary)),
                ),
                text_button("Save", Tone::Primary, Some(UiMessage::SaveLlamaBinaryPath)),
            ]
            .spacing(theme::SPACE_SM),
        ),
    )
}

fn hub_card(state: &AppState) -> Element<'_, UiMessage> {
    let badge = if state.hub.hf_token_configured {
        status_pill("Token configured", theme::SUCCESS)
    } else {
        status_pill("Anonymous", theme::p().text_muted)
    };
    let token_row = split_row(
        studio_input(
            "hf_…",
            &state.hf_token_input,
            UiMessage::HfTokenInputChanged,
        )
        .on_submit(UiMessage::SaveHubSettings)
        .secure(true),
        text_button("Clear", Tone::Ghost, Some(UiMessage::ClearHfToken)),
    );
    let dir_row = split_row(
        studio_input(
            "/absolute/path/to/models",
            &state.default_models_dir_input,
            UiMessage::DefaultModelsDirInputChanged,
        )
        .on_submit(UiMessage::SaveHubSettings),
        row![
            icon_label_button(
                Icon::Folder,
                "Browse…",
                Tone::Subtle,
                Some(UiMessage::OpenFilePicker(FilePickerTarget::ModelsDirectory)),
            ),
            text_button("Save", Tone::Primary, Some(UiMessage::SaveHubSettings)),
        ]
        .spacing(theme::SPACE_SM),
    );
    card(
        "Hugging Face Hub",
        Some(badge),
        column![
            labeled_field(
                "Access token for gated repositories (stored locally)",
                token_row
            ),
            labeled_field("Default models directory", dir_row),
        ]
        .spacing(theme::SPACE_MD),
    )
}

fn remote_card(state: &AppState) -> Element<'_, UiMessage> {
    let kind_picker = pick_list(
        RemoteBackendOption::ALL,
        Some(state.remote_backend_input),
        UiMessage::RemoteBackendSelected,
    )
    .text_size(12.5)
    .padding([8, 10])
    .style(theme::studio_pick_list)
    .menu_style(theme::studio_menu);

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
    let actions = remote_actions(state);
    card(
        "Remote Endpoints",
        None,
        column![
            row![
                container(kind_picker).width(Length::Shrink),
                studio_input(
                    "http://127.0.0.1:11434",
                    &state.remote_url_input,
                    UiMessage::RemoteUrlInputChanged,
                ),
            ]
            .spacing(theme::SPACE_SM)
            .align_y(Center),
            creds,
            actions,
        ]
        .spacing(theme::SPACE_MD),
    )
}

fn remote_actions(state: &AppState) -> Element<'_, UiMessage> {
    split_row(
        checkbox(state.studio.remote_supports_vision)
            .label("Vision / image input")
            .size(16)
            .text_size(12.5)
            .style(theme::studio_checkbox)
            .on_toggle(UiMessage::RemoteVisionToggled),
        row![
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
        .spacing(theme::SPACE_SM),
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

fn status_card(state: &AppState) -> Element<'_, UiMessage> {
    let (engine, engine_tint) = runtime_status(state);
    let (token, token_tint) = if state.hub.hf_token_configured {
        ("Token configured", theme::SUCCESS)
    } else {
        ("Anonymous access", theme::p().text_muted)
    };
    card(
        "Status",
        None,
        column![
            status_line("Inference engine", engine.to_owned(), engine_tint),
            status_line("Hugging Face", token.to_owned(), token_tint),
            status_line(
                "Models directory",
                state.settings.default_models_dir.clone(),
                theme::p().text_muted,
            ),
        ]
        .spacing(theme::SPACE_MD),
    )
}
