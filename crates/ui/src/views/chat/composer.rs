use iced::keyboard::{Key, key::Named};
use iced::widget::{button, column, container, row, text, text_editor, tooltip};
use iced::{Center, Element, Fill, Font, Length};
use yali_core::{ContextLevel, PendingAttachment, estimate_text_tokens, inline_doc_token_budget};

use crate::drop_paste::format_attachment_bytes;
use crate::icons::{Icon, icon};
use crate::layout_state::shortcut_message;
use crate::message::{ActiveView, FilePickerTarget, PromptPresetChoice, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::chat::FEED_MAX_WIDTH;
use crate::views::widgets::{icon_button, single_line, truncate, with_tooltip};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let is_streaming = state.is_streaming();
    let overlay_open = state.has_blocking_overlay();
    let mut dock = column![].spacing(6);
    if !state.studio.pending_attachments.is_empty() {
        dock = dock.push(attachment_chips(state));
    }
    if has_blocked_vision_attachments(state) {
        dock = dock.push(vision_disabled_hint(state));
    }
    dock = dock
        .push(
            text_editor(&state.composer_content)
                .placeholder("Send a message…")
                .on_action(UiMessage::ComposerAction)
                .key_binding(move |key_press| {
                    composer_key_binding(key_press, is_streaming, overlay_open)
                })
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
        theme::SPACE_LG,
        theme::SPACE_LG,
        theme::SPACE_LG,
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
    let inline_budget = inline_doc_token_budget(state.active_params().context_length);
    let total_doc_tokens: u32 = state
        .studio
        .pending_attachments
        .iter()
        .filter_map(|a| match a {
            PendingAttachment::Text(t) => Some(estimate_text_tokens(&t.content)),
            PendingAttachment::Image(_) => None,
        })
        .fold(0_u32, u32::saturating_add);
    let bm25_active = total_doc_tokens > inline_budget;
    let chips = state
        .studio
        .pending_attachments
        .iter()
        .enumerate()
        .map(|(idx, att)| {
            let (kind, label, bytes, is_doc) = match att {
                PendingAttachment::Text(t) => {
                    (Icon::Code, t.filename.as_str(), t.content.len(), true)
                }
                PendingAttachment::Image(i) => (
                    Icon::Eye,
                    i.filename.as_str(),
                    i.estimated_decoded_bytes(),
                    false,
                ),
            };
            let mut chip_row = row![
                icon(kind, 12.0, theme::p().text_secondary),
                single_line(truncate(label, 24))
                    .size(11.5)
                    .color(theme::p().text),
                single_line(format_attachment_bytes(bytes))
                    .size(10.5)
                    .font(Font::MONOSPACE)
                    .color(theme::p().text_muted),
            ]
            .spacing(6)
            .align_y(Center);
            if is_doc && bm25_active {
                chip_row = chip_row.push(
                    single_line("BM25")
                        .size(10)
                        .font(Font::MONOSPACE)
                        .color(theme::p().accent_hover),
                );
            }
            chip_row = chip_row.push(
                button(icon(Icon::XClose, 11.0, theme::p().text_muted))
                    .padding(3)
                    .style(theme::ghost_button)
                    .on_press(UiMessage::RemoveAttachment(idx)),
            );
            container(chip_row)
                .padding(theme::pad(2.0, 4.0, 2.0, 8.0))
                .style(theme::neutral_pill)
                .into()
        });
    row(chips).spacing(6).wrap().into()
}

fn toolbar(state: &AppState) -> Element<'_, UiMessage> {
    let allow_images = state.active_vision_enabled();
    let attach_tip = if allow_images {
        "Attach PDF, code, text, or image"
    } else if state.active_model_supports_vision() {
        "Attach PDF, code, or text (Vision is OFF)"
    } else {
        "Attach PDF, code, or text file"
    };
    let preset_label = match state.selected_prompt_preset_choice() {
        PromptPresetChoice::Preset(p) => truncate(&p.name, 16),
        PromptPresetChoice::None => truncate(&state.selected_sampling_choice().to_string(), 16),
    };
    let preset_badge = button(
        row![
            icon(Icon::Sliders, 12.0, theme::p().text_muted),
            single_line(preset_label)
                .size(11.5)
                .color(theme::p().text_secondary),
        ]
        .spacing(5)
        .align_y(Center),
    )
    .padding([4, 7])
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
    .spacing(4)
    .align_y(Center);
    if state.active_model_supports_vision() {
        left = left.push(vision_toggle_chip(state));
    }

    let right = row![context_meter(state), send_or_stop(state)]
        .spacing(6)
        .align_y(Center);

    row![
        container(left.wrap()).width(Fill),
        container(right).width(Length::Shrink),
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
            single_line("Think").size(11.5).font(theme::SEMIBOLD),
        ]
        .spacing(5)
        .align_y(Center),
    )
    .padding([4, 9])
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
            single_line("Vision").size(11.5).font(theme::SEMIBOLD),
        ]
        .spacing(5)
        .align_y(Center),
    )
    .padding([4, 9])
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
    let has_payload = state.composer_has_text || !state.studio.pending_attachments.is_empty();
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
    let pill = container(
        single_line(label)
            .size(11)
            .font(Font::MONOSPACE)
            .color(tint),
    )
    .padding([3, 7])
    .style(theme::neutral_pill);
    with_tooltip(pill, "Estimated context usage", tooltip::Position::Top)
}

fn composer_key_binding(
    key_press: text_editor::KeyPress,
    is_streaming: bool,
    overlay_open: bool,
) -> Option<text_editor::Binding<UiMessage>> {
    if !matches!(key_press.status, text_editor::Status::Focused { .. }) {
        return None;
    }
    if (key_press.modifiers.command() || key_press.modifiers.control())
        && !key_press.modifiers.alt()
    {
        let latin = key_press.key.to_latin(key_press.physical_key);
        if !key_press.modifiers.shift() && matches!(latin, Some('v' | 'V')) {
            return Some(text_editor::Binding::Custom(UiMessage::ComposerPaste));
        }
        if let Some(message) =
            shortcut_message(latin, key_press.modifiers.shift(), ActiveView::Chat)
        {
            return Some(text_editor::Binding::Custom(message));
        }
    }
    match key_press.key.as_ref() {
        Key::Named(Named::Escape) if is_streaming => {
            Some(text_editor::Binding::Custom(UiMessage::EscapePressed))
        }
        Key::Named(Named::Escape) => Some(text_editor::Binding::Sequence(vec![
            text_editor::Binding::Unfocus,
            text_editor::Binding::Custom(UiMessage::EscapePressed),
        ])),
        Key::Named(Named::Enter) if overlay_open => {
            Some(text_editor::Binding::Custom(UiMessage::Ignore))
        }
        Key::Named(Named::Enter) if key_press.modifiers.shift() => {
            Some(text_editor::Binding::Enter)
        }
        Key::Named(Named::Enter) => Some(text_editor::Binding::Custom(UiMessage::SubmitPrompt)),
        _ => text_editor::Binding::from_key_press(key_press),
    }
}
