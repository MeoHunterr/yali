use iced::font::{self, Font};
use iced::widget::{button, checkbox, column, container, row, scrollable, space, text, text_input};
use iced::{Center, Element, Fill};

use crate::message::{ActiveView, LibraryTab, UiMessage};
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

    let mut layout = column![header].width(Fill).height(Fill);
    if let Some(onboarding) = engine_card::onboarding_banner(state) {
        layout = layout.push(onboarding);
    }
    if let Some(banner) = render_feedback_banner(state) {
        layout = layout.push(banner);
    }
    layout.push(body).into()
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
    let content = column![
        render_local_gguf_section(state),
        render_registered_models(state),
    ]
    .spacing(theme::SPACE_LG)
    .padding(theme::SPACE_LG)
    .width(Fill);

    scrollable(content)
        .width(Fill)
        .height(Fill)
        .style(theme::studio_scrollable)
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
    let gguf_row = row![
        text_input("/absolute/path/to/model.gguf", &state.gguf_path_input)
            .on_input(UiMessage::GgufPathInputChanged)
            .on_submit(UiMessage::RegisterGgufModel)
            .size(13)
            .padding([6, 10])
            .style(theme::studio_text_input),
        text_input(
            "Companion mmproj.gguf (optional, auto-detected)",
            &state.studio.gguf_mmproj_input,
        )
        .on_input(UiMessage::GgufMmprojInputChanged)
        .width(260)
        .size(13)
        .padding([6, 10])
        .style(theme::studio_text_input),
        text_input("Display name (optional)", &state.gguf_name_input)
            .on_input(UiMessage::GgufNameInputChanged)
            .width(190)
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
            text("Register Local GGUF File")
                .size(14)
                .color(theme::TEXT_PRIMARY),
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
