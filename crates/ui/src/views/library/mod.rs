mod cards;

use iced::widget::{checkbox, column, row, scrollable, space, text_input};
use iced::{Center, Element, Fill};

use crate::icons::Icon;
use crate::message::{ActiveView, FilePickerTarget, LibraryTab, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::engine_card;
use crate::views::hub::downloads;
use crate::views::widgets::{Tone, hairline_h, icon_label_button, section_label, view_header};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let (title, subtitle) = match state.hub.library_tab {
        LibraryTab::Installed => ("Library", format!("{} installed", state.models.len())),
        LibraryTab::Downloads => (
            "Downloads",
            format!("{} active", state.hub.active_download_count()),
        ),
    };
    let header = view_header(
        title,
        Some(subtitle),
        icon_label_button(
            Icon::Search,
            "Find models",
            Tone::Subtle,
            Some(UiMessage::SwitchView(ActiveView::ModelSearch)),
        ),
    );
    let body: Element<'_, UiMessage> = match state.hub.library_tab {
        LibraryTab::Installed => installed_tab(state),
        LibraryTab::Downloads => downloads::full_list_view(state),
    };
    column![header, body].width(Fill).height(Fill).into()
}

fn installed_tab(state: &AppState) -> Element<'_, UiMessage> {
    let mut content = column![]
        .spacing(theme::SPACE_XL)
        .padding([theme::SPACE_LG, theme::SPACE_XL])
        .width(Fill);
    if let Some(install_card) = engine_card::contextual_install_card(state) {
        content = content.push(install_card);
    }
    content = content
        .push(cards::installed_models(state))
        .push(hairline_h())
        .push(register_section(state));

    scrollable(content)
        .height(Fill)
        .style(theme::studio_scrollable)
        .into()
}

fn path_row<'a>(
    placeholder: &'a str,
    value: &'a str,
    on_input: fn(String) -> UiMessage,
    target: FilePickerTarget,
) -> Element<'a, UiMessage> {
    row![
        text_input(placeholder, value)
            .on_input(on_input)
            .size(12.5)
            .padding([7, 10])
            .style(theme::studio_text_input),
        icon_label_button(
            Icon::Folder,
            "Browse…",
            Tone::Subtle,
            Some(UiMessage::OpenFilePicker(target)),
        ),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center)
    .into()
}

fn register_section(state: &AppState) -> Element<'_, UiMessage> {
    let controls = row![
        text_input("Display name (auto-filled)", &state.gguf_name_input)
            .on_input(UiMessage::GgufNameInputChanged)
            .width(240)
            .size(12.5)
            .padding([7, 10])
            .style(theme::studio_text_input),
        checkbox(state.gguf_supports_reasoning)
            .label("Reasoning / <think> support")
            .size(15)
            .text_size(12.5)
            .on_toggle(UiMessage::GgufReasoningToggled),
        space::horizontal(),
        icon_label_button(
            Icon::Plus,
            "Register model",
            Tone::Primary,
            Some(UiMessage::RegisterGgufModel),
        ),
    ]
    .spacing(theme::SPACE_MD)
    .align_y(Center);

    column![
        section_label("REGISTER LOCAL GGUF"),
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
        controls,
    ]
    .spacing(theme::SPACE_SM)
    .into()
}
