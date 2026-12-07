mod cards;
mod offload;

use iced::widget::{button, checkbox, column, container, row, text_input};
use iced::{Center, Element, Fill, Length};

use crate::icons::Icon;
use crate::message::{ActiveView, FilePickerTarget, LibraryTab, UiMessage, format_bytes_gib};
use crate::state::AppState;
use crate::theme;
use crate::views::engine_card::{library_runtime_section, runtime_status};
use crate::views::hub::downloads;
use crate::views::resources::system_resources_card;
use crate::views::widgets::{
    Tone, card, count_pill, icon_button, icon_label_button, page_header, scroll_page, single_line,
    split_row, wrapped,
};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let actions = row![
        tab_switch(state.hub.library_tab),
        icon_label_button(
            Icon::Search,
            "Find models",
            Tone::Primary,
            Some(UiMessage::SwitchView(ActiveView::ModelSearch)),
        ),
    ]
    .spacing(theme::SPACE_MD)
    .align_y(Center);
    let header = page_header(
        "Library",
        Some(count_pill(format!("{} installed", state.models.len()))),
        actions,
    );

    let main_card = match state.hub.library_tab {
        LibraryTab::Installed => cards::installed_models(state),
        LibraryTab::Downloads => card(
            "Downloads",
            Some(count_pill(format!(
                "{} active",
                state.hub.active_download_count()
            ))),
            downloads::jobs_list(state, None),
        ),
    };
    let mut left = column![library_runtime_section(state)].spacing(theme::GRID_GAP);
    if state.layout.import_gguf_open {
        left = left.push(register_card(state));
    }
    left = left.push(main_card);
    let right =
        column![system_resources_card(state), storage_info_card(state)].spacing(theme::GRID_GAP);
    scroll_page(
        header,
        crate::views::widgets::two_column(left, right, (7, 3)),
    )
}

fn tab_switch<'a>(active: LibraryTab) -> Element<'a, UiMessage> {
    let pill = |label: &'a str, tab: LibraryTab| -> Element<'a, UiMessage> {
        button(single_line(label).size(12.5).font(theme::SEMIBOLD))
            .padding([5, 12])
            .style(theme::nav_pill(active == tab))
            .on_press(UiMessage::SelectLibraryTab(tab))
            .into()
    };
    container(
        row![
            pill("Installed", LibraryTab::Installed),
            pill("Downloads", LibraryTab::Downloads)
        ]
        .spacing(2),
    )
    .padding(3)
    .style(theme::nav_track)
    .into()
}

fn path_row<'a>(
    placeholder: &'a str,
    value: &'a str,
    on_input: fn(String) -> UiMessage,
    target: FilePickerTarget,
) -> Element<'a, UiMessage> {
    split_row(
        text_input(placeholder, value)
            .on_input(on_input)
            .size(12.5)
            .padding([8, 10])
            .style(theme::studio_text_input),
        icon_label_button(
            Icon::Folder,
            "Browse…",
            Tone::Subtle,
            Some(UiMessage::OpenFilePicker(target)),
        ),
    )
}

fn register_card_actions() -> Element<'static, UiMessage> {
    row![
        icon_label_button(
            Icon::Plus,
            "Register model",
            Tone::Primary,
            Some(UiMessage::RegisterGgufModel),
        ),
        icon_button(
            Icon::XClose,
            "Hide import form",
            Some(UiMessage::ToggleImportGguf),
        ),
    ]
    .spacing(theme::SPACE_XS)
    .align_y(Center)
    .into()
}

fn register_card(state: &AppState) -> Element<'_, UiMessage> {
    let options = row![
        container(
            text_input("Display name (auto-filled)", &state.gguf_name_input)
                .on_input(UiMessage::GgufNameInputChanged)
                .size(12.5)
                .padding([8, 10])
                .style(theme::studio_text_input),
        )
        .width(Fill),
        container(
            checkbox(state.gguf_supports_reasoning)
                .label("Reasoning / <think>")
                .size(16)
                .text_size(12.5)
                .style(theme::studio_checkbox)
                .on_toggle(UiMessage::GgufReasoningToggled),
        )
        .width(Length::Shrink),
    ]
    .spacing(theme::SPACE_MD)
    .align_y(Center);

    card(
        "Import Local GGUF",
        Some(register_card_actions()),
        column![
            path_row(
                "/absolute/path/to/model.gguf",
                &state.gguf_path_input,
                UiMessage::GgufPathInputChanged,
                FilePickerTarget::GgufModel,
            ),
            path_row(
                "Companion mmproj.gguf (optional, auto-detected)",
                &state.studio.gguf_mmproj_input,
                UiMessage::GgufMmprojInputChanged,
                FilePickerTarget::GgufMmproj,
            ),
            options,
        ]
        .spacing(theme::SPACE_SM),
    )
}

fn info_line<'a>(label: &'a str, value: String) -> Element<'a, UiMessage> {
    let pal = theme::p();
    column![
        single_line(label).size(11).color(pal.text_muted),
        wrapped(value).size(12).color(pal.text_secondary),
    ]
    .spacing(2)
    .into()
}

fn storage_info_card(state: &AppState) -> Element<'_, UiMessage> {
    let (status, _) = runtime_status(state);
    let binary = if state.settings.llama_binary_path.trim().is_empty() {
        "Not set".to_owned()
    } else {
        state.settings.llama_binary_path.clone()
    };
    let on_disk: u64 = state
        .models
        .iter()
        .filter_map(|m| m.gguf.as_ref().map(|g| g.file_size_bytes))
        .fold(0_u64, u64::saturating_add);
    card(
        "Runtime & Storage Info",
        None,
        column![
            info_line("Runtime", status.to_owned()),
            info_line("llama-server binary", binary),
            info_line(
                "Models directory",
                state.settings.default_models_dir.clone()
            ),
            info_line(
                "Local GGUF footprint",
                format!(
                    "{} across {} models",
                    format_bytes_gib(on_disk),
                    state.models.len()
                ),
            ),
        ]
        .spacing(theme::SPACE_MD),
    )
}
