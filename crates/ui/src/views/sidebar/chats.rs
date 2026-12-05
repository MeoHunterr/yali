use iced::widget::{button, column, container, hover, row, scrollable, space, text, text_input};
use iced::{Center, Element, Fill};
use yali_core::Conversation;

use crate::icons::{Icon, icon};
use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{icon_button, section_label, truncate};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let header = row![
        section_label("CHATS"),
        space::horizontal(),
        icon_button(Icon::Plus, "New chat  Ctrl+N", Some(UiMessage::NewChat)),
    ]
    .align_y(Center)
    .padding([0.0, theme::SPACE_XS]);

    let search = text_input("Search chats", &state.search_query)
        .on_input(UiMessage::SearchChanged)
        .size(12.5)
        .padding([6, 10])
        .style(theme::studio_text_input);

    column![header, search, conversation_list(state)]
        .spacing(theme::SPACE_SM)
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
        return container(text(msg).size(12).color(theme::TEXT_MUTED))
            .padding([theme::SPACE_SM, theme::SPACE_SM])
            .into();
    }
    let active_id = state.active_conversation_id.as_ref();
    let rows = visible
        .into_iter()
        .map(|conv| conversation_row(conv, active_id == Some(&conv.id)));
    scrollable(column(rows).spacing(1).width(Fill))
        .height(Fill)
        .style(theme::studio_scrollable)
        .into()
}

fn conversation_row(conv: &Conversation, is_selected: bool) -> Element<'_, UiMessage> {
    let title = if conv.title.trim().is_empty() {
        "Untitled".to_owned()
    } else {
        truncate(conv.title.trim(), 26)
    };
    let title_color = if is_selected {
        theme::TEXT_PRIMARY
    } else {
        theme::TEXT_SECONDARY
    };
    let base = button(
        row![
            text(title)
                .size(13)
                .color(title_color)
                .wrapping(text::Wrapping::None),
            space::horizontal(),
            text(conv.messages.len().to_string())
                .size(10.5)
                .color(theme::TEXT_MUTED),
        ]
        .align_y(Center),
    )
    .width(Fill)
    .padding([7, 10])
    .style(theme::list_item_button(is_selected))
    .on_press(UiMessage::SelectConversation(conv.id.clone()));

    let delete = container(
        button(icon(Icon::Trash, 13.0, theme::TEXT_MUTED))
            .padding([4, 6])
            .style(theme::subtle_button)
            .on_press(UiMessage::DeleteConversation(conv.id.clone())),
    )
    .align_right(Fill)
    .center_y(Fill)
    .padding([0, 4]);

    hover(base, delete)
}
