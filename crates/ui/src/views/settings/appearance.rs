use iced::widget::{button, column, row};
use iced::{Center, Element, Fill};
use yali_core::ThemeMode;

use crate::icons::{Icon, icon};
use crate::message::{SettingsAction, UiMessage};
use crate::settings_types::{ChatFontScale, MessageLayoutStyle};
use crate::state::AppState;
use crate::theme;
use crate::views::settings::setting_toggle;
use crate::views::widgets::{card, labeled_field, single_line};

pub(crate) fn theme_card(state: &AppState) -> Element<'_, UiMessage> {
    card(
        "Theme",
        None,
        row![
            theme_option(ThemeMode::Dark, state.theme_mode),
            theme_option(ThemeMode::Light, state.theme_mode),
        ]
        .spacing(theme::SPACE_MD),
    )
}

fn theme_option<'a>(mode: ThemeMode, current: ThemeMode) -> Element<'a, UiMessage> {
    let (kind, label, hint) = match mode {
        ThemeMode::Dark => (
            Icon::Moon,
            "Dark (Graphite)",
            "Default · low-glare graphite",
        ),
        ThemeMode::Light => (Icon::Sun, "Light (Paper)", "Bright paper surfaces"),
    };
    let is_active = mode == current;
    let pal = theme::p();
    let tint = if is_active {
        pal.accent
    } else {
        pal.text_secondary
    };
    button(
        row![
            icon(kind, theme::ICON_MD, tint),
            column![
                single_line(label).size(13).font(theme::SEMIBOLD),
                single_line(hint).size(11).color(pal.text_muted),
            ]
            .spacing(2),
        ]
        .spacing(theme::SPACE_MD)
        .align_y(Center),
    )
    .width(Fill)
    .padding([10, 14])
    .style(theme::list_item_button(is_active))
    .on_press(UiMessage::SetThemeMode(mode))
    .into()
}

pub(crate) fn typography_card(state: &AppState) -> Element<'_, UiMessage> {
    let mut scale_row = row![].spacing(6).align_y(Center);
    for scale in ChatFontScale::ALL {
        let active = state.settings.chat_font_scale == scale;
        scale_row = scale_row.push(
            button(single_line(scale.label()).size(12))
                .padding([6, 12])
                .style(theme::chip_button(active))
                .on_press(UiMessage::Settings(SettingsAction::SetChatFontScale(scale))),
        );
    }

    let mut layout_row = row![].spacing(6).align_y(Center);
    for style in MessageLayoutStyle::ALL {
        let active = state.settings.message_layout_style == style;
        let desc = match style {
            MessageLayoutStyle::Bubble => "Bubble (user pill + studio card)",
            MessageLayoutStyle::Block => "Block (full-width technical blocks)",
        };
        layout_row = layout_row.push(
            button(single_line(desc).size(12))
                .padding([6, 12])
                .style(theme::chip_button(active))
                .on_press(UiMessage::Settings(SettingsAction::SetMessageLayout(style))),
        );
    }

    card(
        "Typography & Density",
        None,
        column![
            labeled_field("Chat font scale", scale_row.wrap()),
            labeled_field("Message layout style", layout_row.wrap()),
            setting_toggle(
                state.settings.expand_chat_full_width,
                "Expand chat container to full window width",
                "Uses the full horizontal canvas instead of a centered 780px reading column.",
                |v| UiMessage::Settings(SettingsAction::SetExpandChatFullWidth(v)),
            ),
        ]
        .spacing(theme::SPACE_MD),
    )
}

pub(crate) fn streaming_ux_card(state: &AppState) -> Element<'_, UiMessage> {
    card(
        "Streaming & Reasoning UX",
        None,
        column![
            setting_toggle(
                state.settings.auto_scroll_while_generating,
                "Auto-scroll while generating",
                "Follows new tokens automatically and pauses whenever you scroll up.",
                |v| UiMessage::Settings(SettingsAction::SetAutoScroll(v)),
            ),
            setting_toggle(
                state.settings.expand_reasoning_by_default,
                "Expand <think> reasoning blocks by default",
                "Keeps completed reasoning panels expanded instead of collapsed.",
                |v| UiMessage::Settings(SettingsAction::SetExpandReasoningDefault(v)),
            ),
            setting_toggle(
                state.settings.auto_collapse_reasoning_on_answer,
                "Auto-collapse reasoning when answer begins",
                "Folds the live thinking box automatically as soon as the final answer streams.",
                |v| UiMessage::Settings(SettingsAction::SetAutoCollapseReasoning(v)),
            ),
            setting_toggle(
                state.settings.render_markdown_by_default,
                "Render Markdown by default (uncheck for Raw Plaintext)",
                "Switch between formatted Markdown + highlighted code blocks and raw monospace text.",
                |v| UiMessage::Settings(SettingsAction::SetRenderMarkdownDefault(v)),
            ),
            setting_toggle(
                state.settings.show_message_telemetry,
                "Show TTFT & tok/s telemetry on messages",
                "Displays time-to-first-token, token speed, and output token count in message headers.",
                |v| UiMessage::Settings(SettingsAction::SetShowMessageTelemetry(v)),
            ),
        ]
        .spacing(theme::SPACE_MD),
    )
}
