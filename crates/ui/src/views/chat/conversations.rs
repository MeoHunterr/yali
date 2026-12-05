use iced::widget::{button, column, container, hover, row, scrollable, text, text_input};
use iced::{Center, Element, Fill, Length};
use yali_core::Conversation;

use crate::icons::{Icon, icon};
use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{card_sized, count_pill, single_line, wrapped};

pub const CONVERSATIONS_WIDTH: f32 = 240.0;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let search = text_input("Search chats", &state.search_query)
        .on_input(UiMessage::SearchChanged)
        .size(12.5)
        .padding([7, 10])
        .style(theme::studio_text_input);
    let body = column![search, conversation_list(state)]
        .spacing(theme::SPACE_SM)
        .height(Fill);
    container(card_sized(
        "Conversations",
        Some(count_pill(state.conversations.len().to_string())),
        body,
        Fill,
    ))
    .width(Length::Fixed(CONVERSATIONS_WIDTH))
    .height(Fill)
    .into()
}

fn conversation_list(state: &AppState) -> Element<'_, UiMessage> {
    let visible = state.visible_conversations();
    if visible.is_empty() {
        let msg = if state.search_query.trim().is_empty() {
            "No chats yet. Press Ctrl+N to start one."
        } else {
            "No matching chats."
        };
        return container(wrapped(msg).size(12).color(theme::p().text_muted))
            .padding([theme::SPACE_SM, theme::SPACE_XS])
            .into();
    }
    let active_id = state.active_conversation_id.as_ref();
    let rows = visible
        .into_iter()
        .map(|conv| conversation_row(conv, active_id == Some(&conv.id)));
    scrollable(column(rows).spacing(2).width(Fill))
        .height(Fill)
        .style(theme::studio_scrollable)
        .into()
}

fn conversation_row(conv: &Conversation, is_selected: bool) -> Element<'_, UiMessage> {
    let pal = theme::p();
    let title = if conv.title.trim().is_empty() {
        "Untitled"
    } else {
        conv.title.trim()
    };
    let title_color = if is_selected {
        pal.text
    } else {
        pal.text_secondary
    };
    let base = button(
        row![
            container(single_line(title).size(13).color(title_color))
                .width(Fill)
                .clip(true),
            text(conv.messages.len().to_string())
                .size(10.5)
                .color(pal.text_muted),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
    )
    .width(Fill)
    .padding([7, 10])
    .style(theme::list_item_button(is_selected))
    .on_press(UiMessage::SelectConversation(conv.id.clone()));

    let delete = container(
        button(icon(Icon::Trash, 13.0, pal.text_muted))
            .padding([4, 6])
            .style(theme::subtle_button)
            .on_press(UiMessage::DeleteConversation(conv.id.clone())),
    )
    .align_right(Fill)
    .center_y(Fill)
    .padding([0, 4]);

    hover(base, delete)
}
