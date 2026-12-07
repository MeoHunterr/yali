use iced::widget::{column, row};
use iced::{Center, Element, Font};

use crate::icons::Icon;
use crate::message::{FilePickerTarget, SettingsAction, UiMessage};
use crate::settings_state::UpdateCheckState;
use crate::state::AppState;
use crate::theme;
use crate::views::settings::{setting_toggle, studio_input};
use crate::views::widgets::{
    Tone, card, icon_button, icon_label_button, labeled_field, single_line, split_row, status_pill,
    text_button, wrapped,
};

pub(crate) fn app_info_card(state: &AppState) -> Element<'_, UiMessage> {
    let version = env!("CARGO_PKG_VERSION");
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    let target = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let checking = matches!(state.settings_ui.update_status, UpdateCheckState::Checking);
    let status_el = update_status_badge(&state.settings_ui.update_status);

    let info = column![
        row![
            single_line(format!("yali v{version}"))
                .size(14)
                .font(theme::SEMIBOLD),
            status_pill(format!("{target} · {profile}"), theme::p().text_secondary),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
        wrapped("Pure Rust native Local AI Studio (iced + wgpu + llama.cpp).")
            .size(12)
            .color(theme::p().text_muted),
    ]
    .spacing(4);

    let controls = row![
        status_el,
        icon_label_button(
            Icon::Refresh,
            if checking {
                "Checking…"
            } else {
                "Check for updates"
            },
            Tone::Subtle,
            (!checking).then_some(UiMessage::Settings(SettingsAction::CheckForUpdates)),
        ),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    card("App Info & Updates", None, split_row(info, controls))
}

fn update_status_badge(status: &UpdateCheckState) -> Element<'_, UiMessage> {
    match status {
        UpdateCheckState::Idle => single_line("").size(11).into(),
        UpdateCheckState::Checking => status_pill("Checking GitHub…", theme::p().accent),
        UpdateCheckState::UpToDate { current } => {
            status_pill(format!("Up to date (v{current})"), theme::SUCCESS)
        }
        UpdateCheckState::UpdateAvailable { latest, .. } => {
            status_pill(format!("Update available: v{latest}"), theme::WARNING)
        }
        UpdateCheckState::Failed(_) => status_pill("Update check failed", theme::DANGER),
    }
}

pub(crate) fn workflow_card(state: &AppState) -> Element<'_, UiMessage> {
    card(
        "Workflow Preferences",
        None,
        column![
            setting_toggle(
                state.settings.auto_open_downloads_popover,
                "Open Downloads popover automatically when starting a download",
                "Shows live transfer progress immediately after clicking Download in Model Search.",
                |v| UiMessage::Settings(SettingsAction::SetAutoOpenDownloads(v)),
            ),
            setting_toggle(
                state.settings.always_show_preload_panel,
                "Always show Pre-Load configuration panel when picking a model",
                "When disabled, clicking a model in Ctrl+L loads immediately using your Model Defaults.",
                |v| UiMessage::Settings(SettingsAction::SetAlwaysShowPreload(v)),
            ),
            setting_toggle(
                state.settings.confirm_before_delete,
                "Confirm before deleting conversations or models",
                "Requires two-click confirmation before removing items from Chat or Library.",
                |v| UiMessage::Settings(SettingsAction::SetConfirmBeforeDelete(v)),
            ),
        ]
        .spacing(theme::SPACE_MD),
    )
}

pub(crate) fn storage_card(state: &AppState) -> Element<'_, UiMessage> {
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
        "Storage Locations & Logs",
        None,
        column![
            labeled_field("Default models directory", dir_row),
            readonly_path_row(
                "App data & SQLite database directory",
                &state.settings_ui.app_data_dir
            ),
            readonly_path_row(
                "Runtime & llama-server logs directory",
                &state.settings_ui.runtime_logs_dir
            ),
        ]
        .spacing(theme::SPACE_MD),
    )
}

fn readonly_path_row<'a>(label: &'a str, path: &'a str) -> Element<'a, UiMessage> {
    labeled_field(
        label,
        split_row(
            wrapped(path)
                .size(11.5)
                .font(Font::MONOSPACE)
                .color(theme::p().text_secondary),
            row![
                icon_button(
                    Icon::Copy,
                    "Copy path",
                    Some(UiMessage::Settings(SettingsAction::CopyPath(
                        path.to_owned()
                    ))),
                ),
                icon_label_button(
                    Icon::Folder,
                    "Open folder",
                    Tone::Subtle,
                    Some(UiMessage::Settings(SettingsAction::OpenDirectory(
                        path.to_owned()
                    ))),
                ),
            ]
            .spacing(theme::SPACE_XS)
            .align_y(Center),
        ),
    )
}
