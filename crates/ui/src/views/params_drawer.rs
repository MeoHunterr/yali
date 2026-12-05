use iced::Font;
use iced::widget::{
    button, column, container, pick_list, row, rule, slider, space, text, text_input,
};
use iced::{Center, Element, Fill};

use crate::message::{PromptPresetChoice, SamplingChoice, UiMessage};
use crate::state::AppState;
use crate::theme;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let prompt_col = render_prompt_column(state);
    let sampling_col = render_sampling_column(state);

    container(
        column![
            row![prompt_col, rule::vertical(1), sampling_col]
                .spacing(theme::SPACE_MD)
                .width(Fill),
        ]
        .padding(theme::SPACE_MD),
    )
    .width(Fill)
    .style(theme::header_bar)
    .into()
}

fn render_prompt_column(state: &AppState) -> Element<'_, UiMessage> {
    let selected = state.selected_prompt_preset_choice();
    let deletable_id = match &selected {
        PromptPresetChoice::Preset(p) if !p.is_builtin => Some(p.id.clone()),
        _ => None,
    };

    let picker_row = row![
        text("System Prompt").size(12.5).color(theme::TEXT_PRIMARY),
        space::horizontal(),
        pick_list(
            state.prompt_preset_choices(),
            Some(selected),
            UiMessage::SelectPromptPreset,
        )
        .text_size(12)
        .padding([4, 8])
        .style(theme::studio_pick_list),
        button(text("Delete").size(11))
            .padding([4, 8])
            .style(theme::danger_button)
            .on_press_maybe(deletable_id.map(UiMessage::DeletePromptPreset)),
    ]
    .spacing(theme::SPACE_XS)
    .align_y(Center);

    let prompt_box = text_input(
        "System instructions applied to this conversation…",
        &state.studio.system_prompt_input,
    )
    .on_input(UiMessage::SystemPromptChanged)
    .size(12.5)
    .padding([6, 10])
    .style(theme::studio_text_input);

    let save_row = row![
        text_input("New preset name…", &state.studio.preset_name_input)
            .on_input(UiMessage::PresetNameChanged)
            .on_submit(UiMessage::SavePromptPreset)
            .size(12)
            .padding([5, 8])
            .style(theme::studio_text_input),
        button(text("Save Preset").size(11.5))
            .padding([5, 10])
            .style(theme::subtle_button)
            .on_press(UiMessage::SavePromptPreset),
    ]
    .spacing(theme::SPACE_XS)
    .align_y(Center);

    column![picker_row, prompt_box, save_row]
        .spacing(theme::SPACE_SM)
        .width(Fill)
        .into()
}

fn render_sampling_column(state: &AppState) -> Element<'_, UiMessage> {
    let params = state.active_params();
    let selected = state.selected_sampling_choice();
    let deletable_id = match &selected {
        SamplingChoice::Profile(p) if !p.is_builtin => Some(p.id.clone()),
        _ => None,
    };

    let header_row = row![
        text("Sampling Profile")
            .size(12.5)
            .color(theme::TEXT_PRIMARY),
        space::horizontal(),
        pick_list(
            state.sampling_choices(),
            Some(selected),
            UiMessage::SelectSamplingChoice,
        )
        .text_size(12)
        .padding([4, 8])
        .style(theme::studio_pick_list),
        button(text("Delete").size(11))
            .padding([4, 8])
            .style(theme::danger_button)
            .on_press_maybe(deletable_id.map(UiMessage::DeleteSamplingProfile)),
    ]
    .spacing(theme::SPACE_XS)
    .align_y(Center);

    let sliders = render_sampling_sliders(params);
    let numeric_row = render_numeric_and_save_row(state);

    column![header_row, sliders, numeric_row]
        .spacing(theme::SPACE_XS)
        .width(Fill)
        .into()
}

fn render_sampling_sliders(params: &yali_core::GenerationParams) -> Element<'_, UiMessage> {
    let sliders_top = row![
        labeled_slider(
            "temp",
            params.temperature,
            0.0..=2.0,
            0.01,
            UiMessage::TemperatureChanged,
        ),
        labeled_slider(
            "top_p",
            params.top_p,
            0.05..=1.0,
            0.01,
            UiMessage::TopPChanged,
        ),
    ]
    .spacing(theme::SPACE_MD);

    let sliders_bottom = row![
        labeled_slider(
            "min_p",
            params.min_p,
            0.0..=1.0,
            0.01,
            UiMessage::MinPChanged,
        ),
        labeled_slider(
            "repeat",
            params.repeat_penalty,
            1.0..=2.0,
            0.01,
            UiMessage::RepeatPenaltyChanged,
        ),
    ]
    .spacing(theme::SPACE_MD);

    column![sliders_top, sliders_bottom]
        .spacing(theme::SPACE_XS)
        .into()
}

fn labeled_slider<'a>(
    name: &'static str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    on_change: fn(f32) -> UiMessage,
) -> Element<'a, UiMessage> {
    column![
        row![
            text(name).size(11).color(theme::TEXT_SECONDARY),
            space::horizontal(),
            text!("{value:.2}")
                .size(11)
                .font(Font::MONOSPACE)
                .color(theme::ACCENT),
        ],
        slider(range, value, on_change)
            .step(step)
            .style(theme::studio_slider),
    ]
    .spacing(2)
    .width(Fill)
    .into()
}

fn render_numeric_and_save_row(state: &AppState) -> Element<'_, UiMessage> {
    row![
        text("ctx:").size(11.5).color(theme::TEXT_SECONDARY),
        text_input("4096", &state.studio.ctx_size_input)
            .on_input(UiMessage::CtxSizeInputChanged)
            .width(68)
            .size(11.5)
            .padding([4, 6])
            .style(theme::studio_text_input),
        text("max:").size(11.5).color(theme::TEXT_SECONDARY),
        text_input("auto", &state.studio.max_tokens_input)
            .on_input(UiMessage::MaxTokensInputChanged)
            .width(62)
            .size(11.5)
            .padding([4, 6])
            .style(theme::studio_text_input),
        text("seed:").size(11.5).color(theme::TEXT_SECONDARY),
        text_input("rnd", &state.studio.seed_input)
            .on_input(UiMessage::SeedInputChanged)
            .width(64)
            .size(11.5)
            .padding([4, 6])
            .style(theme::studio_text_input),
        space::horizontal(),
        text_input("Profile name…", &state.studio.profile_name_input)
            .on_input(UiMessage::ProfileNameChanged)
            .on_submit(UiMessage::SaveSamplingProfile)
            .width(115)
            .size(11.5)
            .padding([4, 6])
            .style(theme::studio_text_input),
        button(text("Save").size(11.5))
            .padding([4, 9])
            .style(theme::subtle_button)
            .on_press(UiMessage::SaveSamplingProfile),
    ]
    .spacing(5)
    .align_y(Center)
    .into()
}
