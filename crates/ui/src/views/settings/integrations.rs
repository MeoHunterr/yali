use iced::widget::{column, row};
use iced::{Center, Element};
use yali_core::BackendKind;

use crate::icons::Icon;
use crate::message::{ActiveView, SettingsAction, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::settings::{setting_toggle, studio_input};
use crate::views::widgets::{
    Tone, card, hairline_h, icon_label_button, labeled_field, split_row, status_pill, text_button,
    wrapped,
};

pub(crate) fn hf_card(state: &AppState) -> Element<'_, UiMessage> {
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
        row![
            text_button("Clear", Tone::Ghost, Some(UiMessage::ClearHfToken)),
            text_button("Save", Tone::Primary, Some(UiMessage::SaveHubSettings)),
        ]
        .spacing(theme::SPACE_SM),
    );
    card(
        "Hugging Face Hub",
        Some(badge),
        labeled_field(
            "Access token for gated repositories (stored locally with 0600 permissions)",
            token_row,
        ),
    )
}

pub(crate) fn remote_providers_card(state: &AppState) -> Element<'_, UiMessage> {
    card(
        "Remote Inference Providers",
        None,
        column![ollama_section(state), hairline_h(), openai_section(state)]
            .spacing(theme::SPACE_MD),
    )
}

fn ollama_section(state: &AppState) -> Element<'_, UiMessage> {
    let pinging = state.settings_ui.ollama_ping_in_flight;
    let ollama_row = split_row(
        studio_input(
            "http://127.0.0.1:11434",
            &state.settings_ui.ollama_url_input,
            |v| UiMessage::Settings(SettingsAction::OllamaUrlInputChanged(v)),
        )
        .on_submit(UiMessage::Settings(SettingsAction::SaveOllamaUrl)),
        row![
            icon_label_button(
                Icon::Zap,
                if pinging {
                    "Testing…"
                } else {
                    "Test connection"
                },
                Tone::Subtle,
                (!pinging).then_some(UiMessage::Settings(SettingsAction::TestOllamaConnection)),
            ),
            text_button(
                "Save & sync",
                Tone::Primary,
                Some(UiMessage::Settings(SettingsAction::SaveOllamaUrl)),
            ),
        ]
        .spacing(theme::SPACE_SM),
    );
    let mut col = column![labeled_field("Ollama endpoint URL", ollama_row)].spacing(6);
    if let Some((ok, detail)) = &state.settings_ui.ollama_ping_status {
        let tint = if *ok { theme::SUCCESS } else { theme::DANGER };
        col = col.push(wrapped(detail.as_str()).size(11.5).color(tint));
    }
    col.into()
}

fn openai_section(state: &AppState) -> Element<'_, UiMessage> {
    column![
        labeled_field(
            "OpenAI-compatible base URL",
            studio_input(
                "https://api.openai.com/v1",
                &state.settings_ui.openai_url_input,
                |v| UiMessage::Settings(SettingsAction::OpenAiUrlInputChanged(v)),
            )
            .on_submit(UiMessage::Settings(SettingsAction::SaveOpenAiCredentials)),
        ),
        labeled_field(
            "OpenAI-compatible Bearer API key (optional)",
            split_row(
                studio_input("sk-…", &state.settings_ui.openai_key_input, |v| {
                    UiMessage::Settings(SettingsAction::OpenAiKeyInputChanged(v))
                },)
                .on_submit(UiMessage::Settings(SettingsAction::SaveOpenAiCredentials))
                .secure(true),
                row![
                    icon_label_button(
                        Icon::Refresh,
                        "Sync",
                        Tone::Subtle,
                        Some(UiMessage::RefreshBackendModels(
                            BackendKind::OpenAiCompatible,
                        )),
                    ),
                    text_button(
                        "Save",
                        Tone::Primary,
                        Some(UiMessage::Settings(SettingsAction::SaveOpenAiCredentials)),
                    ),
                ]
                .spacing(theme::SPACE_SM),
            ),
        ),
    ]
    .spacing(theme::SPACE_SM)
    .into()
}

pub(crate) fn local_server_card(state: &AppState) -> Element<'_, UiMessage> {
    let badge = if state.server.status.running {
        status_pill(
            format!("Listening :{}", state.server.status.port),
            theme::SUCCESS,
        )
    } else {
        status_pill(
            format!("Stopped (port {})", state.settings.api_server_port),
            theme::p().text_muted,
        )
    };

    card(
        "Local Model Server Defaults",
        Some(badge),
        column![
            setting_toggle(
                state.settings.auto_start_api_server,
                "Auto-start Local Model Server on app launch",
                "Starts the loopback OpenAI-compatible HTTP server automatically at startup.",
                |v| UiMessage::Settings(SettingsAction::SetAutoStartApiServer(v)),
            ),
            row![icon_label_button(
                Icon::Server,
                "Open Model Server workspace",
                Tone::Subtle,
                Some(UiMessage::SwitchView(ActiveView::Server)),
            )]
            .align_y(Center),
        ]
        .spacing(theme::SPACE_MD),
    )
}
