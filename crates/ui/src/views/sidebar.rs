use iced::font::{self, Font};
use iced::widget::{button, column, container, row, rule, scrollable, space, text, text_input};
use iced::{Center, Element, Fill};
use yali_core::{Conversation, HardwareProfile};

use crate::message::{ActiveView, UiMessage, format_bytes_gib};
use crate::state::AppState;
use crate::theme;

const SIDEBAR_WIDTH: f32 = 276.0;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let top_controls = render_top_controls(state);
    let list_view = render_conversation_list(state);
    let hw_badge = render_hardware_badge(state.hardware.as_ref());

    container(
        column![
            top_controls,
            rule::horizontal(1),
            list_view,
            rule::horizontal(1),
            hw_badge,
        ]
        .spacing(theme::SPACE_SM)
        .padding(theme::SPACE_MD)
        .height(Fill),
    )
    .width(SIDEBAR_WIDTH)
    .height(Fill)
    .style(theme::sidebar_shell)
    .into()
}

fn render_top_controls(state: &AppState) -> Element<'_, UiMessage> {
    let bold_font = Font {
        weight: font::Weight::Bold,
        ..Font::default()
    };
    let (toggle_target, toggle_label) = match state.active_view {
        ActiveView::Chat => (
            ActiveView::Models,
            format!("Models ({})", state.models.len()),
        ),
        ActiveView::Models => (ActiveView::Chat, "Chat".to_owned()),
    };

    let brand_row = row![
        text("YALI")
            .size(16)
            .font(bold_font)
            .color(theme::TEXT_PRIMARY),
        space::horizontal(),
        button(text(toggle_label).size(12))
            .padding([5, 10])
            .style(theme::subtle_button)
            .on_press(UiMessage::SwitchView(toggle_target)),
    ]
    .align_y(Center);

    let new_chat_btn = button(
        row![
            text("+ New Chat").size(13),
            space::horizontal(),
            text("Ctrl+N").size(11),
        ]
        .align_y(Center)
        .width(Fill),
    )
    .width(Fill)
    .padding([8, 12])
    .style(theme::primary_button)
    .on_press(UiMessage::NewChat);

    let search_box = text_input("Search conversations…", &state.search_query)
        .on_input(UiMessage::SearchChanged)
        .size(13)
        .padding([7, 10])
        .style(theme::studio_text_input);

    column![brand_row, new_chat_btn, search_box]
        .spacing(theme::SPACE_SM)
        .into()
}

fn render_conversation_list(state: &AppState) -> Element<'_, UiMessage> {
    let visible = state.visible_conversations();
    if visible.is_empty() {
        let msg = if state.search_query.trim().is_empty() {
            "No chats yet"
        } else {
            "No matching chats"
        };
        return container(text(msg).size(12).color(theme::TEXT_MUTED))
            .width(Fill)
            .height(Fill)
            .padding(theme::SPACE_MD)
            .into();
    }

    let active_id = state.active_conversation_id.as_ref();
    let items = visible
        .into_iter()
        .map(|conv| render_conversation_row(conv, active_id == Some(&conv.id)));

    scrollable(column(items).spacing(theme::SPACE_XS).width(Fill))
        .width(Fill)
        .height(Fill)
        .style(theme::studio_scrollable)
        .into()
}

fn render_conversation_row(conv: &Conversation, is_selected: bool) -> Element<'_, UiMessage> {
    let title = if conv.title.trim().is_empty() {
        "Untitled"
    } else {
        conv.title.as_str()
    };
    let select_btn = button(
        column![
            text(title).size(13).wrapping(text::Wrapping::None),
            text!("{} msgs", conv.messages.len())
                .size(11)
                .color(theme::TEXT_MUTED),
        ]
        .spacing(2)
        .width(Fill),
    )
    .width(Fill)
    .padding([6, 8])
    .style(theme::conversation_row_button(is_selected))
    .on_press(UiMessage::SelectConversation(conv.id.clone()));

    let delete_btn = button(text("×").size(14))
        .padding([5, 8])
        .style(theme::ghost_button)
        .on_press(UiMessage::DeleteConversation(conv.id.clone()));

    row![select_btn, delete_btn]
        .spacing(theme::SPACE_XS)
        .align_y(Center)
        .width(Fill)
        .into()
}

fn render_hardware_badge(hardware: Option<&HardwareProfile>) -> Element<'_, UiMessage> {
    let body: Element<'_, UiMessage> = match hardware {
        None => text("Hardware: probing…")
            .size(11)
            .color(theme::TEXT_MUTED)
            .into(),
        Some(hw) => {
            let ram_line = format!(
                "RAM {} / {} free",
                format_bytes_gib(hw.available_system_ram_bytes),
                format_bytes_gib(hw.total_system_ram_bytes),
            );
            let (gpu_title, vram_line, dot_color) = if let Some(gpu) = hw.gpus.first() {
                (
                    gpu.name.clone(),
                    format!(
                        "VRAM {} / {} free",
                        format_bytes_gib(hw.free_vram_bytes()),
                        format_bytes_gib(hw.total_vram_bytes()),
                    ),
                    theme::SUCCESS,
                )
            } else {
                (
                    format!("CPU Mode ({} cores)", hw.cpu_cores),
                    "No discrete GPU detected".to_owned(),
                    theme::WARNING,
                )
            };
            column![
                row![
                    text("●").size(10).color(dot_color),
                    text(gpu_title).size(12).color(theme::TEXT_PRIMARY),
                ]
                .spacing(6)
                .align_y(Center),
                text(vram_line).size(11).color(theme::TEXT_SECONDARY),
                text(ram_line).size(11).color(theme::TEXT_MUTED),
            ]
            .spacing(2)
            .into()
        }
    };

    button(body)
        .width(Fill)
        .padding([8, 10])
        .style(theme::subtle_button)
        .on_press(UiMessage::ProbeHardware)
        .into()
}
