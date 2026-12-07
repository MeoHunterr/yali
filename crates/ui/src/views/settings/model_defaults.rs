use iced::widget::{button, column, row, slider, text_editor};
use iced::{Center, Element, Font, Length};
use yali_core::MAX_ATTACHMENTS_PER_TURN;

use crate::message::{SettingsAction, UiMessage};
use crate::settings_state::DEFAULT_CTX_PRESETS;
use crate::settings_types::{ContextLengthPolicy, ImageDimensionLimit};
use crate::state::AppState;
use crate::theme;
use crate::views::settings::{setting_toggle, studio_input};
use crate::views::widgets::{
    Tone, card, labeled_field, single_line, split_row, status_pill, text_button, wrapped,
};

pub(crate) fn context_policy_card(state: &AppState) -> Element<'_, UiMessage> {
    let mut policy_row = row![].spacing(6).align_y(Center);
    for policy in ContextLengthPolicy::ALL {
        let active = state.settings.context_length_policy == policy;
        policy_row = policy_row.push(
            button(single_line(policy.label()).size(12))
                .padding([6, 12])
                .style(theme::chip_button(active))
                .on_press(UiMessage::Settings(SettingsAction::SetContextLengthPolicy(
                    policy,
                ))),
        );
    }

    let mut body = column![
        labeled_field("Context length policy", policy_row.wrap()),
        wrapped("Applied consistently to new models, Startup Warm-Load, and Local Model Server.")
            .size(11.5)
            .color(theme::p().text_muted),
    ]
    .spacing(theme::SPACE_MD);

    if state.settings.context_length_policy == ContextLengthPolicy::Custom {
        let mut presets = row![].spacing(6).align_y(Center);
        for ctx in DEFAULT_CTX_PRESETS {
            let active = state.settings.default_context_length == ctx;
            let label = format!("{}K", ctx / 1024);
            presets = presets.push(
                button(single_line(label).size(11.5).font(Font::MONOSPACE))
                    .padding([5, 10])
                    .style(theme::chip_button(active))
                    .on_press(UiMessage::Settings(SettingsAction::SelectDefaultCtxPreset(
                        ctx,
                    ))),
            );
        }
        let custom_input = split_row(
            studio_input("4096", &state.settings_ui.default_ctx_input, |v| {
                UiMessage::Settings(SettingsAction::DefaultCtxInputChanged(v))
            })
            .on_submit(UiMessage::Settings(SettingsAction::CommitDefaultCtxInput)),
            text_button(
                "Apply",
                Tone::Subtle,
                Some(UiMessage::Settings(SettingsAction::CommitDefaultCtxInput)),
            ),
        );
        body = body
            .push(labeled_field("Quick presets", presets.wrap()))
            .push(labeled_field("Custom token count", custom_input));
    }
    card("Default Context Length Policy", None, body)
}

pub(crate) fn generation_defaults_card(state: &AppState) -> Element<'_, UiMessage> {
    let prompt_editor = column![
        text_editor(&state.settings_ui.default_system_prompt)
            .placeholder("Optional global system prompt applied to new chats…")
            .on_action(|a| UiMessage::Settings(SettingsAction::DefaultSystemPromptAction(a)))
            .min_height(72.0)
            .max_height(160.0)
            .size(12.5)
            .padding([8, 10])
            .style(theme::studio_text_editor),
        row![text_button(
            "Save system prompt",
            Tone::Primary,
            Some(UiMessage::Settings(SettingsAction::SaveDefaultSystemPrompt)),
        )],
    ]
    .spacing(theme::SPACE_SM);

    card(
        "Default Generation & System Prompt",
        None,
        column![
            labeled_field("Global default system prompt", prompt_editor),
            param_slider(
                "Temperature",
                state.settings.default_temperature,
                0.0..=2.0,
                0.05,
                |v| UiMessage::Settings(SettingsAction::DefaultTemperatureChanged(v)),
            ),
            param_slider(
                "Top P",
                state.settings.default_top_p,
                0.05..=1.0,
                0.05,
                |v| UiMessage::Settings(SettingsAction::DefaultTopPChanged(v)),
            ),
            param_slider(
                "Min P",
                state.settings.default_min_p,
                0.0..=0.5,
                0.01,
                |v| UiMessage::Settings(SettingsAction::DefaultMinPChanged(v)),
            ),
            setting_toggle(
                state.settings.default_thinking_enabled,
                "Enable Thinking by default when model supports reasoning",
                "Applies automatically when selecting reasoning-capable models.",
                |v| UiMessage::Settings(SettingsAction::SetDefaultThinking(v)),
            ),
        ]
        .spacing(theme::SPACE_MD),
    )
}

fn param_slider<'a>(
    label: &'a str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    on_change: fn(f32) -> UiMessage,
) -> Element<'a, UiMessage> {
    column![
        split_row(
            single_line(label).size(12).color(theme::p().text_secondary),
            single_line(format!("{value:.2}"))
                .size(12)
                .font(Font::MONOSPACE)
                .color(theme::p().text),
        ),
        slider(range, value, on_change)
            .step(step)
            .width(Length::Fill)
            .on_release(UiMessage::Settings(SettingsAction::CommitDefaultSampling))
            .style(theme::studio_slider),
    ]
    .spacing(4)
    .into()
}

pub(crate) fn vision_limits_card(state: &AppState) -> Element<'_, UiMessage> {
    let mut dims = row![].spacing(6).align_y(Center);
    for limit in ImageDimensionLimit::ALL {
        let active = state.settings.max_image_dimension == limit;
        dims = dims.push(
            button(single_line(limit.label()).size(12).font(Font::MONOSPACE))
                .padding([6, 12])
                .style(theme::chip_button(active))
                .on_press(UiMessage::Settings(SettingsAction::SetMaxImageDimension(
                    limit,
                ))),
        );
    }

    card(
        "Vision Image Input Limits",
        Some(status_pill(
            format!("Max {MAX_ATTACHMENTS_PER_TURN} attachments / turn"),
            theme::p().text_secondary,
        )),
        column![
            labeled_field("Maximum image dimension", dims.wrap()),
            wrapped("Rejects oversized Vision images above the chosen width/height limit before encoding.")
                .size(11.5)
                .color(theme::p().text_muted),
        ]
        .spacing(theme::SPACE_SM),
    )
}
