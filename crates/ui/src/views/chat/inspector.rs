use iced::widget::{
    column, container, pick_list, row, scrollable, slider, space, text, text_editor, text_input,
};
use iced::{Center, Element, Fill, Font, Length};

use crate::icons::Icon;
use crate::message::{PromptPresetChoice, SamplingChoice, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::chat::composer::{think_toggle_chip, vision_toggle_chip};
use crate::views::chat::inspector_runtime::runtime_section;
use crate::views::chat::inspector_vram::vram_saver_section;
use crate::views::resources::system_resources_card;
use crate::views::widgets::{Tone, card, hairline_h, icon_button, section_label, text_button};

pub const PARAMETERS_WIDTH: f32 = 260.0;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let body = column![
        capabilities_section(state),
        hairline_h(),
        prompt_section(state),
        hairline_h(),
        sampling_section(state),
        hairline_h(),
        vram_saver_section(state),
        hairline_h(),
        runtime_section(state),
    ]
    .spacing(theme::SPACE_LG);
    let params = card(
        "Parameters & Presets",
        Some(icon_button(
            Icon::XClose,
            "Close parameters  Ctrl+I",
            Some(UiMessage::ToggleInspector),
        )),
        body,
    );
    container(
        scrollable(
            column![params, system_resources_card(state)]
                .spacing(theme::GRID_GAP)
                .padding(theme::pad(0.0, theme::SPACE_SM, 0.0, 0.0)),
        )
        .height(Fill)
        .style(theme::studio_scrollable),
    )
    .width(Length::Fixed(PARAMETERS_WIDTH))
    .height(Fill)
    .into()
}

fn picker_with_delete<'a, T>(
    choices: Vec<T>,
    selected: T,
    on_select: fn(T) -> UiMessage,
    delete: Option<UiMessage>,
) -> Element<'a, UiMessage>
where
    T: ToString + PartialEq + Clone + 'a,
{
    row![
        pick_list(choices, Some(selected), on_select)
            .width(Fill)
            .text_size(12.5)
            .padding([5, 8])
            .style(theme::studio_pick_list)
            .menu_style(theme::studio_menu),
        icon_button(Icon::Trash, "Delete custom entry", delete),
    ]
    .spacing(4)
    .align_y(Center)
    .into()
}

fn capabilities_section(state: &AppState) -> Element<'_, UiMessage> {
    let mut chips = row![think_toggle_chip(state)].spacing(8).align_y(Center);
    if state.active_model_supports_vision() {
        chips = chips.push(vision_toggle_chip(state));
    }
    column![section_label("REASONING & VISION"), chips.wrap()]
        .spacing(theme::SPACE_SM)
        .into()
}

fn prompt_section(state: &AppState) -> Element<'_, UiMessage> {
    let selected = state.selected_prompt_preset_choice();
    let deletable = match &selected {
        PromptPresetChoice::Preset(p) if !p.is_builtin => {
            Some(UiMessage::DeletePromptPreset(p.id.clone()))
        }
        _ => None,
    };
    column![
        section_label("SYSTEM PROMPT"),
        picker_with_delete(
            state.prompt_preset_choices(),
            selected,
            UiMessage::SelectPromptPreset,
            deletable,
        ),
        text_editor(&state.studio.system_prompt_content)
            .placeholder("You are a helpful assistant…")
            .on_action(UiMessage::SystemPromptAction)
            .min_height(78.0)
            .max_height(180.0)
            .size(12.5)
            .padding([7, 10])
            .style(theme::studio_text_editor),
        row![
            text_input("Preset name", &state.studio.preset_name_input)
                .on_input(UiMessage::PresetNameChanged)
                .on_submit(UiMessage::SavePromptPreset)
                .size(12)
                .padding([6, 8])
                .style(theme::studio_text_input),
            text_button("Save", Tone::Subtle, Some(UiMessage::SavePromptPreset)),
        ]
        .spacing(6)
        .align_y(Center),
    ]
    .spacing(theme::SPACE_SM)
    .into()
}

pub(super) fn value_row<'a>(
    name: &'a str,
    value: String,
    control: Element<'a, UiMessage>,
) -> Element<'a, UiMessage> {
    column![
        row![
            text(name).size(12).color(theme::p().text_secondary),
            space::horizontal(),
            text(value)
                .size(11.5)
                .font(Font::MONOSPACE)
                .color(theme::p().text),
        ]
        .align_y(Center),
        control,
    ]
    .spacing(6)
    .into()
}

fn float_slider<'a>(
    name: &'a str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    on_change: fn(f32) -> UiMessage,
) -> Element<'a, UiMessage> {
    value_row(
        name,
        format!("{value:.2}"),
        slider(range, value, on_change)
            .step(0.01_f32)
            .on_release(UiMessage::CommitGenerationParams)
            .style(theme::studio_slider)
            .into(),
    )
}

fn sampling_section(state: &AppState) -> Element<'_, UiMessage> {
    let params = state.active_params();
    let selected = state.selected_sampling_choice();
    let deletable = match &selected {
        SamplingChoice::Profile(p) if !p.is_builtin => {
            Some(UiMessage::DeleteSamplingProfile(p.id.clone()))
        }
        _ => None,
    };
    column![
        section_label("SAMPLING"),
        picker_with_delete(
            state.sampling_choices(),
            selected,
            UiMessage::SelectSamplingChoice,
            deletable,
        ),
        float_slider(
            "temperature",
            params.temperature,
            0.0..=2.0,
            UiMessage::TemperatureChanged
        ),
        float_slider("top_p", params.top_p, 0.05..=1.0, UiMessage::TopPChanged),
        float_slider("min_p", params.min_p, 0.0..=1.0, UiMessage::MinPChanged),
        float_slider(
            "repeat_penalty",
            params.repeat_penalty,
            1.0..=2.0,
            UiMessage::RepeatPenaltyChanged,
        ),
        row![
            text_input("Profile name", &state.studio.profile_name_input)
                .on_input(UiMessage::ProfileNameChanged)
                .on_submit(UiMessage::SaveSamplingProfile)
                .size(12)
                .padding([6, 8])
                .style(theme::studio_text_input),
            text_button("Save", Tone::Subtle, Some(UiMessage::SaveSamplingProfile)),
        ]
        .spacing(6)
        .align_y(Center),
    ]
    .spacing(theme::SPACE_MD)
    .into()
}
