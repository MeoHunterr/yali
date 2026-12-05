use iced::Font;
use iced::keyboard::{Key, key::Named};
use iced::widget::{
    button, column, container, pick_list, progress_bar, row, space, text, text_editor, text_input,
};
use iced::{Center, Element, Fill};
use yali_core::{ContextLevel, PendingAttachment};

use crate::message::{ActiveView, FilePickerTarget, UiMessage};
use crate::state::AppState;
use crate::theme;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let is_streaming = state.is_streaming();
    let mut composer_items: Vec<Element<'_, UiMessage>> = Vec::new();

    if !state.studio.pending_attachments.is_empty() {
        composer_items.push(render_attachment_chips(state));
    }
    if state.studio.attach_bar_open {
        composer_items.push(render_attach_bar(state));
    }

    let editor = text_editor(&state.composer_content)
        .placeholder("Message model… (Enter to send, Shift+Enter for newline)")
        .on_action(UiMessage::ComposerAction)
        .key_binding(move |key_press| composer_key_binding(key_press, is_streaming))
        .min_height(54.0)
        .max_height(176.0)
        .padding(10.0)
        .size(14.0)
        .style(theme::studio_text_editor);

    composer_items.push(editor.into());
    composer_items.push(render_toolbar(state));

    container(
        container(column(composer_items).spacing(theme::SPACE_SM))
            .padding(theme::SPACE_SM)
            .style(theme::composer_box),
    )
    .width(Fill)
    .padding([8, 16])
    .into()
}

fn render_attachment_chips(state: &AppState) -> Element<'_, UiMessage> {
    let chips = state
        .studio
        .pending_attachments
        .iter()
        .enumerate()
        .map(|(idx, att)| {
            let (icon, meta) = match att {
                PendingAttachment::Text(t) => {
                    ("📄", format!("{} ({} B)", t.filename, t.content.len()))
                }
                PendingAttachment::Image(i) => (
                    "🖼",
                    format!("{} ({} B)", i.filename, i.estimated_decoded_bytes()),
                ),
            };
            container(
                row![
                    text!("{icon} {meta}").size(11.5).color(theme::TEXT_PRIMARY),
                    button(text("×").size(12))
                        .padding([1, 5])
                        .style(theme::ghost_button)
                        .on_press(UiMessage::RemoveAttachment(idx)),
                ]
                .spacing(4)
                .align_y(Center),
            )
            .padding([3, 8])
            .style(theme::code_header)
            .into()
        });
    row(chips).spacing(theme::SPACE_XS).into()
}

fn render_attach_bar(state: &AppState) -> Element<'_, UiMessage> {
    let allow_images = state.active_model_supports_vision();
    let placeholder = if allow_images {
        "Path to local code/text file or Vision image (.png, .jpg, .webp)…"
    } else {
        "Path to local source-code or UTF-8 text file…"
    };
    row![
        text_input(placeholder, &state.studio.attach_path_input)
            .on_input(UiMessage::AttachPathChanged)
            .on_submit(UiMessage::RequestAttachFile)
            .size(12.5)
            .padding([6, 10])
            .style(theme::studio_text_input),
        button(text("Browse…").size(12))
            .padding([6, 10])
            .style(theme::subtle_button)
            .on_press(UiMessage::OpenFilePicker(
                FilePickerTarget::ChatAttachment { allow_images },
            )),
        button(text("Add").size(12))
            .padding([6, 12])
            .style(theme::primary_button)
            .on_press(UiMessage::RequestAttachFile),
        button(text("Close").size(12))
            .padding([6, 10])
            .style(theme::ghost_button)
            .on_press(UiMessage::ToggleAttachBar),
    ]
    .spacing(theme::SPACE_XS)
    .align_y(Center)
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

    let allow_images = state.active_model_supports_vision();
    let attach_btn = button(text("📎 Attach").size(12))
        .padding([5, 10])
        .style(theme::subtle_button)
        .on_press(UiMessage::OpenFilePicker(
            FilePickerTarget::ChatAttachment { allow_images },
        ));

    let meter_view = render_context_meter(state);
    let action_btn = render_send_or_stop_button(state);

    let mut bar = row![selector, attach_btn]
        .spacing(theme::SPACE_SM)
        .align_y(Center);
    if state.active_model_supports_vision() {
        bar = bar.push(
            container(text("Vision").size(11))
                .padding([2, 8])
                .style(theme::pill_badge(theme::ACCENT)),
        );
    }
    bar.push(space::horizontal())
        .push(meter_view)
        .push(action_btn)
        .into()
}

fn render_send_or_stop_button(state: &AppState) -> Element<'_, UiMessage> {
    if state.is_streaming() {
        return button(text("■ Stop").size(13))
            .padding([7, 16])
            .style(theme::danger_button)
            .on_press(UiMessage::CancelStream)
            .into();
    }
    let has_payload = !state.composer_content.text().trim().is_empty()
        || !state.studio.pending_attachments.is_empty();
    let can_send = has_payload && state.active_model_id.is_some();
    let send_btn = button(text("Send ↵").size(13))
        .padding([7, 16])
        .style(theme::primary_button);
    if can_send {
        send_btn.on_press(UiMessage::SubmitPrompt).into()
    } else {
        send_btn.into()
    }
}

fn render_context_meter(state: &AppState) -> Element<'_, UiMessage> {
    let meter = state.context_meter();
    let tint = match meter.level {
        ContextLevel::Normal => theme::SUCCESS,
        ContextLevel::Warning => theme::WARNING,
        ContextLevel::Critical => theme::DANGER,
    };
    let overflow_tag = if meter.estimated_tokens > meter.ctx_size {
        " · Overflow"
    } else {
        ""
    };
    let label = format!(
        "{} / {} ctx{}",
        meter.estimated_tokens, meter.ctx_size, overflow_tag
    );
    let bar = progress_bar(0.0..=1.0, meter.usage_ratio.clamp(0.0, 1.0))
        .length(72)
        .girth(6)
        .style(theme::studio_progress_bar(tint));

    row![
        bar,
        container(text(label).size(11).font(Font::MONOSPACE))
            .padding([2, 8])
            .style(theme::pill_badge(tint)),
    ]
    .spacing(6)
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
