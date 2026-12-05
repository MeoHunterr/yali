use iced::keyboard::{Key, key::Named};
use iced::widget::{button, column, container, pick_list, row, space, text, text_editor};
use iced::{Center, Element, Fill};

use crate::message::{ActiveView, UiMessage};
use crate::state::AppState;
use crate::theme;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let is_streaming = state.is_streaming();
    let editor = text_editor(&state.composer_content)
        .placeholder("Message model… (Enter to send, Shift+Enter for newline)")
        .on_action(UiMessage::ComposerAction)
        .key_binding(move |key_press| composer_key_binding(key_press, is_streaming))
        .min_height(54.0)
        .max_height(176.0)
        .padding(10.0)
        .size(14.0)
        .style(theme::studio_text_editor);

    let toolbar = render_toolbar(state);
    container(
        container(column![editor, toolbar].spacing(theme::SPACE_SM))
            .padding(theme::SPACE_SM)
            .style(theme::composer_box),
    )
    .width(Fill)
    .padding([8, 16])
    .into()
}

fn render_toolbar(state: &AppState) -> Element<'_, UiMessage> {
    let choices = state.model_choices();
    let selector: Element<'_, UiMessage> = if choices.is_empty() {
        button(text("+ Find / Add Models").size(12))
            .padding([6, 10])
            .style(theme::subtle_button)
            .on_press(UiMessage::SwitchView(ActiveView::ModelSearch))
            .into()
    } else {
        pick_list(
            choices,
            state.selected_model_choice(),
            UiMessage::SelectActiveModel,
        )
        .placeholder("Select active model…")
        .text_size(12.5)
        .padding([5, 10])
        .style(theme::studio_pick_list)
        .into()
    };

    let action_btn: Element<'_, UiMessage> = if state.is_streaming() {
        button(text("■ Stop").size(13))
            .padding([7, 16])
            .style(theme::danger_button)
            .on_press(UiMessage::CancelStream)
            .into()
    } else {
        let can_send =
            !state.composer_content.text().trim().is_empty() && state.active_model_id.is_some();
        let send_btn = button(text("Send ↵").size(13))
            .padding([7, 16])
            .style(theme::primary_button);
        if can_send {
            send_btn.on_press(UiMessage::SubmitPrompt).into()
        } else {
            send_btn.into()
        }
    };

    row![
        selector,
        space::horizontal(),
        text("Enter send · Shift+Enter newline · Ctrl+N new · Esc stop")
            .size(11)
            .color(theme::TEXT_MUTED),
        action_btn,
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center)
    .into()
}

fn composer_key_binding(
    key_press: text_editor::KeyPress,
    is_streaming: bool,
) -> Option<text_editor::Binding<UiMessage>> {
    if !matches!(key_press.status, text_editor::Status::Focused { .. }) {
        return None;
    }

    if (key_press.modifiers.command() || key_press.modifiers.control())
        && key_press.key.to_latin(key_press.physical_key) == Some('n')
    {
        return Some(text_editor::Binding::Custom(UiMessage::NewChat));
    }

    match key_press.key.as_ref() {
        Key::Named(Named::Escape) => {
            if is_streaming {
                Some(text_editor::Binding::Custom(UiMessage::CancelStream))
            } else {
                Some(text_editor::Binding::Unfocus)
            }
        }
        Key::Named(Named::Enter) => {
            if key_press.modifiers.shift() {
                Some(text_editor::Binding::Enter)
            } else {
                Some(text_editor::Binding::Custom(UiMessage::SubmitPrompt))
            }
        }
        _ => text_editor::Binding::from_key_press(key_press),
    }
}
