use iced::font::{self, Font};
use iced::widget::{button, checkbox, column, container, row, scrollable, space, text, text_input};
use iced::{Center, Element, Fill};

use crate::message::{ActiveView, FilePickerTarget, LibraryTab, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::engine_card;
use crate::views::hub::downloads;
use crate::views::model_cards::render_registered_models;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let header = render_header(state);
    let body: Element<'_, UiMessage> = match state.hub.library_tab {
        LibraryTab::Installed => render_installed_tab(state),
        LibraryTab::Downloads => downloads::full_list_view(state),
    };

    column![header, body].width(Fill).height(Fill).into()
}

fn render_header(state: &AppState) -> Element<'_, UiMessage> {
    let bold_font = Font {
        weight: font::Weight::Semibold,
        ..Font::default()
    };
    let installed_tab = button(text!("Installed ({})", state.models.len()).size(12))
        .padding([5, 12])
        .style(if state.hub.library_tab == LibraryTab::Installed {
            theme::primary_button
        } else {
            theme::subtle_button
        })
        .on_press(UiMessage::SelectLibraryTab(LibraryTab::Installed));

    let downloads_tab = button(text!("Downloads ({})", state.hub.downloads.len()).size(12))
        .padding([5, 12])
        .style(if state.hub.library_tab == LibraryTab::Downloads {
            theme::primary_button
        } else {
            theme::subtle_button
        })
        .on_press(UiMessage::SelectLibraryTab(LibraryTab::Downloads));

    container(
        row![
            text("Model Library")
                .size(15)
                .font(bold_font)
                .color(theme::TEXT_PRIMARY),
            installed_tab,
            downloads_tab,
            space::horizontal(),
            button(text("Browse Model Search").size(12))
                .padding([5, 12])
                .style(theme::subtle_button)
                .on_press(UiMessage::SwitchView(ActiveView::ModelSearch)),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
    )
    .width(Fill)
    .padding([10, 16])
    .style(theme::header_bar)
    .into()
}

fn render_installed_tab(state: &AppState) -> Element<'_, UiMessage> {
    let mut content = column![]
        .spacing(theme::SPACE_LG)
        .padding(theme::SPACE_LG)
        .width(Fill);
    if let Some(install_card) = engine_card::contextual_install_card(state) {
        content = content.push(install_card);
    }
    content = content
        .push(render_local_gguf_section(state))
        .push(render_registered_models(state));

    scrollable(content)
        .width(Fill)
        .height(Fill)
        .style(theme::studio_scrollable)
        .into()
}

fn render_local_gguf_section(state: &AppState) -> Element<'_, UiMessage> {
    let model_row = row![
        text_input("/absolute/path/to/model.gguf", &state.gguf_path_input)
            .on_input(UiMessage::GgufPathInputChanged)
            .on_submit(UiMessage::RegisterGgufModel)
            .size(13)
            .padding([6, 10])
            .style(theme::studio_text_input),
        button(text("Browse…").size(12))
            .padding([6, 12])
            .style(theme::subtle_button)
            .on_press(UiMessage::OpenFilePicker(FilePickerTarget::GgufModel)),
        text_input("Display name (auto-filled)", &state.gguf_name_input)
            .on_input(UiMessage::GgufNameInputChanged)
            .width(210)
            .size(13)
            .padding([6, 10])
            .style(theme::studio_text_input),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    container(
        column![
            text("Register Local GGUF File")
                .size(14)
                .color(theme::TEXT_PRIMARY),
            model_row,
            render_mmproj_row(state),
            render_gguf_controls_row(state),
        ]
        .spacing(theme::SPACE_SM),
    )
    .width(Fill)
    .padding(theme::SPACE_MD)
    .style(theme::surface_card)
    .into()
}

fn render_mmproj_row(state: &AppState) -> Element<'_, UiMessage> {
    row![
        text_input(
            "Companion mmproj.gguf (optional, auto-detected)",
            &state.studio.gguf_mmproj_input,
        )
        .on_input(UiMessage::GgufMmprojInputChanged)
        .size(13)
        .padding([6, 10])
        .style(theme::studio_text_input),
        button(text("Browse…").size(12))
            .padding([6, 12])
            .style(theme::subtle_button)
            .on_press(UiMessage::OpenFilePicker(FilePickerTarget::GgufMmproj)),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center)
    .into()
}

fn render_gguf_controls_row(state: &AppState) -> Element<'_, UiMessage> {
    row![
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
    .align_y(Center)
    .into()
}
