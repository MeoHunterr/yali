use iced::widget::{button, column, container, row, scrollable};
use iced::{Center, Element, Fill, Font};

use crate::icons::Icon;
use crate::message::{FilePickerTarget, SettingsAction, UiMessage};
use crate::settings_state::IDLE_TTL_PRESETS_MIN;
use crate::state::AppState;
use crate::theme;
use crate::views::engine_card::runtime_card;
use crate::views::settings::{setting_toggle, studio_input};
use crate::views::widgets::{
    Tone, card, icon_label_button, labeled_field, single_line, split_row, status_pill, text_button,
    wrapped,
};

pub(crate) fn engine_card(state: &AppState) -> Element<'_, UiMessage> {
    let binary_row = labeled_field(
        "Custom llama-server binary path",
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
    );
    runtime_card(state, Some(binary_row))
}

pub(crate) fn lifecycle_ttl_card(state: &AppState) -> Element<'_, UiMessage> {
    let mut ttl_chips = row![].spacing(6).align_y(Center);
    for mins in IDLE_TTL_PRESETS_MIN {
        let active = state.settings.idle_ttl_minutes == mins;
        ttl_chips = ttl_chips.push(
            button(
                single_line(format!("{mins} min"))
                    .size(12)
                    .font(Font::MONOSPACE),
            )
            .padding([5, 11])
            .style(theme::chip_button(active))
            .on_press(UiMessage::Settings(SettingsAction::SelectIdleTtlMinutes(
                mins,
            ))),
        );
    }

    let ttl_badge = if state.settings.idle_ttl_enabled {
        status_pill(
            format!("Auto-evict {}m", state.settings.idle_ttl_minutes),
            theme::p().accent,
        )
    } else {
        status_pill("TTL disabled", theme::p().text_muted)
    };

    let mut body = column![
        setting_toggle(
            state.settings.auto_load_last_model,
            "Auto-load last used model on startup",
            "Warm-loads your last active model automatically when launching yali.",
            UiMessage::SetAutoLoadLastModel,
        ),
        setting_toggle(
            state.settings.eject_model_on_exit,
            "Automatically eject model when closing app",
            "Stops llama-server cleanly on exit so 0 MB VRAM remains occupied.",
            UiMessage::SetEjectModelOnExit,
        ),
        setting_toggle(
            state.settings.idle_ttl_enabled,
            "Auto-unload idle model (Max Idle TTL)",
            "Frees 100% GPU VRAM automatically after inactivity; active streams are never interrupted.",
            |v| UiMessage::Settings(SettingsAction::SetIdleTtlEnabled(v)),
        ),
    ]
    .spacing(theme::SPACE_MD);

    if state.settings.idle_ttl_enabled {
        body = body.push(labeled_field("Idle timeout duration", ttl_chips.wrap()));
    }

    card("Lifecycle & Auto-Evict Idle TTL", Some(ttl_badge), body)
}

pub(crate) fn engine_logs_card(state: &AppState) -> Element<'_, UiMessage> {
    let expanded = state.settings_ui.stderr_expanded;
    let controls = row![
        icon_label_button(
            Icon::Refresh,
            "Refresh tail",
            Tone::Subtle,
            Some(UiMessage::Settings(SettingsAction::RefreshStderrPreview)),
        ),
        text_button(
            if expanded {
                "Hide logs"
            } else {
                "Show last 20 lines"
            },
            Tone::Ghost,
            Some(UiMessage::Settings(SettingsAction::ToggleStderrPreview)),
        ),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    let mut body = column![
        wrapped("Inspect the most recent llama-server stderr diagnostics without leaving yali.")
            .size(12)
            .color(theme::p().text_secondary),
    ]
    .spacing(theme::SPACE_SM);

    if expanded {
        let content = state
            .settings_ui
            .stderr_tail
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("No llama-server stderr logs captured yet. Load a local model first.");
        let preview = container(
            scrollable(
                container(
                    wrapped(content)
                        .size(11.5)
                        .font(Font::MONOSPACE)
                        .color(theme::p().text_secondary),
                )
                .width(Fill)
                .padding([8, 10]),
            )
            .style(theme::studio_scrollable),
        )
        .width(Fill)
        .max_height(220.0)
        .style(theme::recessed_box);
        body = body.push(preview);
    }

    card(
        "Engine Verbosity & Diagnostics",
        Some(controls.into()),
        body,
    )
}
