use iced::keyboard::{Key, key::Named};
use iced::widget::{button, column, container, row, space, text, text_editor, text_input, tooltip};
use iced::{Center, Element, Fill, Font};
use yali_core::{ContextLevel, PendingAttachment};

use crate::icons::{Icon, icon};
use crate::layout_state::shortcut_message;
use crate::message::{FilePickerTarget, PromptPresetChoice, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::chat::FEED_MAX_WIDTH;
use crate::views::widgets::{Tone, icon_button, text_button, with_tooltip};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let is_streaming = state.is_streaming();
    let mut dock = column![].spacing(6);
    if !state.studio.pending_attachments.is_empty() {
        dock = dock.push(attachment_chips(state));
    }
    if has_blocked_vision_attachments(state) {
        dock = dock.push(vision_disabled_hint(state));
    }
    if state.studio.attach_bar_open {
        dock = dock.push(attach_bar(state));
    }
    dock = dock
        .push(
            text_editor(&state.composer_content)
                .placeholder("Send a message…")
                .on_action(UiMessage::ComposerAction)
                .key_binding(move |key_press| composer_key_binding(key_press, is_streaming))
                .min_height(44.0)
                .max_height(200.0)
                .padding([6, 4])
                .size(14.5)
                .style(theme::composer_editor),
        )
        .push(toolbar(state));

    container(
        container(dock)
            .padding(theme::pad(10.0, 12.0, 8.0, 12.0))
            .max_width(FEED_MAX_WIDTH)
            .style(theme::composer_dock),
    )
    .center_x(Fill)
    .padding(theme::pad(
        4.0,
        theme::SPACE_XL,
        theme::SPACE_LG,
        theme::SPACE_XL,
    ))
    .into()
}

fn has_blocked_vision_attachments(state: &AppState) -> bool {
    state
        .studio
        .pending_attachments
        .iter()
        .any(|att| matches!(att, PendingAttachment::Image(_)))
        && !state.active_vision_enabled()
}

fn vision_disabled_hint(state: &AppState) -> Element<'_, UiMessage> {
    let msg = if state.active_model_supports_vision() {
        "Vision is OFF — enable the Vision chip below (or remove image attachments) before sending."
    } else {
        "Active model has no Vision support — remove image attachments or switch to a Vision model."
    };
    container(text(msg).size(11.5).color(theme::WARNING))
        .padding([4, 10])
        .style(theme::pill(theme::WARNING))
        .into()
}

fn attachment_chips(state: &AppState) -> Element<'_, UiMessage> {
    let chips = state
        .studio
        .pending_attachments
        .iter()
        .enumerate()
        .map(|(idx, att)| {
            let (kind, label) = match att {
                PendingAttachment::Text(t) => (Icon::Code, t.filename.as_str()),
                PendingAttachment::Image(i) => (Icon::Eye, i.filename.as_str()),
            };
            container(
                row![
                    icon(kind, 12.0, theme::p().text_secondary),
                    text(label).size(11.5).color(theme::p().text),
                    button(icon(Icon::XClose, 11.0, theme::p().text_muted))
                        .padding(3)
                        .style(theme::ghost_button)
                        .on_press(UiMessage::RemoveAttachment(idx)),
                ]
                .spacing(6)
                .align_y(Center),
            )
            .padding(theme::pad(2.0, 4.0, 2.0, 8.0))
            .style(theme::neutral_pill)
            .into()
        });
    row(chips).spacing(6).into()
}

fn attach_bar(state: &AppState) -> Element<'_, UiMessage> {
    let allow_images = state.active_vision_enabled();
    let placeholder = if allow_images {
        "Path to a text file or image…"
    } else if state.active_model_supports_vision() {
        "Path to a code/text file (enable Vision chip for images)…"
    } else {
        "Path to a code/text file…"
    };
    row![
        text_input(placeholder, &state.studio.attach_path_input)
            .on_input(UiMessage::AttachPathChanged)
            .on_submit(UiMessage::RequestAttachFile)
            .size(12.5)
            .padding([6, 10])
            .style(theme::studio_text_input),
        icon_button(
            Icon::Folder,
            "Browse…",
            Some(UiMessage::OpenFilePicker(
                FilePickerTarget::ChatAttachment { allow_images }
            )),
        ),
        text_button("Add", Tone::Primary, Some(UiMessage::RequestAttachFile)),
        icon_button(Icon::XClose, "Close", Some(UiMessage::ToggleAttachBar)),
    ]
    .spacing(theme::SPACE_XS)
    .align_y(Center)
    .into()
}

fn toolbar(state: &AppState) -> Element<'_, UiMessage> {
    let allow_images = state.active_vision_enabled();
    let attach_tip = if allow_images {
        "Attach file or image"
    } else if state.active_model_supports_vision() {
        "Attach code/text file (Vision is OFF)"
    } else {
        "Attach code/text file"
    };
    let preset_label = match state.selected_prompt_preset_choice() {
        PromptPresetChoice::Preset(p) => p.name,
        PromptPresetChoice::None => state.selected_sampling_choice().to_string(),
    };
    let preset_badge = button(
        row![
            icon(Icon::Sliders, 12.0, theme::p().text_muted),
            text(preset_label)
                .size(11.5)
                .color(theme::p().text_secondary),
        ]
        .spacing(6)
        .align_y(Center),
    )
    .padding([4, 8])
    .style(theme::ghost_button)
    .on_press(UiMessage::ToggleInspector);

    let mut left = row![
        icon_button(
            Icon::Plus,
            attach_tip,
            Some(UiMessage::OpenFilePicker(
                FilePickerTarget::ChatAttachment { allow_images }
            )),
        ),
        with_tooltip(preset_badge, "Preset & sampling", tooltip::Position::Top),
        think_toggle_chip(state),
    ]
    .spacing(6)
    .align_y(Center);
    if state.active_model_supports_vision() {
        left = left.push(vision_toggle_chip(state));
    }

    row![
        left,
        space::horizontal(),
        context_meter(state),
        send_or_stop(state)
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center)
    .into()
}

pub(crate) fn think_toggle_chip(state: &AppState) -> Element<'_, UiMessage> {
    let on = state.active_params().thinking_enabled;
    let tint = if on {
        theme::WARNING
    } else {
        theme::p().text_muted
    };
    let btn = button(
        row![
            icon(Icon::Sparkles, 12.0, tint),
            text("Think").size(11.5).font(theme::SEMIBOLD),
        ]
        .spacing(5)
        .align_y(Center),
    )
    .padding([4, 10])
    .style(theme::amber_chip_button(on))
    .on_press(UiMessage::SetThinkingEnabled(!on));
    let tip = if on {
        "Thinking enabled — click to disable"
    } else {
        "Thinking disabled — click to enable"
    };
    with_tooltip(btn, tip, tooltip::Position::Top)
}

pub(crate) fn vision_toggle_chip(state: &AppState) -> Element<'_, UiMessage> {
    let on = state.active_params().vision_enabled;
    let tint = if on {
        theme::p().accent_hover
    } else {
        theme::p().text_muted
    };
    let btn = button(
        row![
            icon(Icon::Eye, 12.0, tint),
            text("Vision").size(11.5).font(theme::SEMIBOLD),
        ]
        .spacing(5)
        .align_y(Center),
    )
    .padding([4, 10])
    .style(theme::chip_button(on))
    .on_press(UiMessage::SetVisionEnabled(!on));
    let tip = if on {
        "Vision enabled (loads mmproj) — click to disable & save VRAM"
    } else {
        "Vision disabled (mmproj unloaded) — click to enable"
    };
    with_tooltip(btn, tip, tooltip::Position::Top)
}

fn send_or_stop(state: &AppState) -> Element<'_, UiMessage> {
    if state.is_streaming() {
        let btn = button(container(icon(Icon::StopSquare, 12.0, theme::p().text)).center(30))
            .padding(0)
            .style(theme::stop_button)
            .on_press(UiMessage::CancelStream);
        return with_tooltip(btn, "Stop  Esc", tooltip::Position::Top);
    }
    let has_payload = !state.composer_content.text().trim().is_empty()
        || !state.studio.pending_attachments.is_empty();
    let can_send =
        has_payload && state.active_model_id.is_some() && !has_blocked_vision_attachments(state);
    let tint = if can_send {
        theme::p().on_accent
    } else {
        theme::p().text_muted
    };
    let btn = button(container(icon(Icon::ArrowUp, theme::ICON_MD, tint)).center(30))
        .padding(0)
        .style(theme::send_button)
        .on_press_maybe(can_send.then_some(UiMessage::SubmitPrompt));
    with_tooltip(btn, "Send  Enter", tooltip::Position::Top)
}

fn context_meter(state: &AppState) -> Element<'_, UiMessage> {
    let meter = state.context_meter();
    let tint = match meter.level {
        ContextLevel::Normal => theme::p().text_muted,
        ContextLevel::Warning => theme::WARNING,
        ContextLevel::Critical => theme::DANGER,
    };
    let label = format!("{} / {}", meter.estimated_tokens, meter.ctx_size);
    let pill = container(text(label).size(11).font(Font::MONOSPACE).color(tint))
        .padding([3, 8])
        .style(theme::neutral_pill);
    with_tooltip(pill, "Estimated context usage", tooltip::Position::Top)
}

fn composer_key_binding(
    key_press: text_editor::KeyPress,
    is_streaming: bool,
) -> Option<text_editor::Binding<UiMessage>> {
    if !matches!(key_press.status, text_editor::Status::Focused { .. }) {
        return None;
    }
    if (key_press.modifiers.command() || key_press.modifiers.control())
        && let Some(message) = shortcut_message(
            key_press.key.to_latin(key_press.physical_key),
            key_press.modifiers.shift(),
        )
    {
        return Some(text_editor::Binding::Custom(message));
    }
    match key_press.key.as_ref() {
        Key::Named(Named::Escape) if is_streaming => {
            Some(text_editor::Binding::Custom(UiMessage::EscapePressed))
        }
        Key::Named(Named::Escape) => Some(text_editor::Binding::Sequence(vec![
            text_editor::Binding::Unfocus,
            text_editor::Binding::Custom(UiMessage::EscapePressed),
        ])),
        Key::Named(Named::Enter) if key_press.modifiers.shift() => {
            Some(text_editor::Binding::Enter)
        }
        Key::Named(Named::Enter) => Some(text_editor::Binding::Custom(UiMessage::SubmitPrompt)),
        _ => text_editor::Binding::from_key_press(key_press),
    }
}
