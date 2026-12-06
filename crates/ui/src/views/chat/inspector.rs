use iced::widget::{
    column, container, pick_list, row, scrollable, slider, space, text, text_editor, text_input,
};
use iced::{Center, Element, Fill, Font, Length};
use yali_core::{GenerationParams, OffloadPlan};

use crate::icons::Icon;
use crate::message::{PromptPresetChoice, SamplingChoice, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::chat::composer::{think_toggle_chip, vision_toggle_chip};
use crate::views::chat::inspector_vram::vram_saver_section;
use crate::views::resources::system_resources_card;
use crate::views::widgets::{Tone, card, hairline_h, icon_button, section_label, text_button};

pub const PARAMETERS_WIDTH: f32 = 280.0;
const MIN_CTX: u32 = 512;
const DEFAULT_CTX_CEILING: u32 = 32_768;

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

fn value_row<'a>(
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

fn ctx_slider(state: &AppState, params: &GenerationParams) -> Element<'static, UiMessage> {
    let model_ctx = state
        .active_model()
        .and_then(|m| m.gguf.as_ref())
        .map_or(0, |g| g.context_length);
    let ceiling = model_ctx
        .max(DEFAULT_CTX_CEILING)
        .max(params.context_length);
    let value = params.context_length.clamp(MIN_CTX, ceiling);
    value_row(
        "ctx_size",
        params.context_length.to_string(),
        slider(MIN_CTX..=ceiling, value, UiMessage::CtxSizeSliderChanged)
            .step(256u32)
            .on_release(UiMessage::CommitGenerationParams)
            .style(theme::studio_slider)
            .into(),
    )
}

fn gpu_layers_slider(state: &AppState) -> Option<Element<'static, UiMessage>> {
    let model = state.active_model()?;
    let gguf = model.gguf.as_ref()?;
    let plan = state
        .offload_plans
        .get(&model.id)
        .copied()
        .unwrap_or(OffloadPlan {
            n_gpu_layers: 0,
            total_layers: gguf.block_count.saturating_add(1),
            estimated_vram_bytes: 0,
            fits_entirely_in_vram: false,
        });
    let id_for_change = model.id.clone();
    Some(value_row(
        "n_gpu_layers",
        format!("{} / {}", plan.n_gpu_layers, plan.total_layers),
        slider(0..=plan.total_layers, plan.n_gpu_layers, move |n| {
            UiMessage::ModelGpuLayersChanged {
                model_id: id_for_change.clone(),
                n_gpu_layers: n,
            }
        })
        .on_release(UiMessage::CommitModelGpuLayers(model.id.clone()))
        .style(theme::studio_slider)
        .into(),
    ))
}

fn runtime_section(state: &AppState) -> Element<'_, UiMessage> {
    let params = state.active_params();
    let mut section = column![
        section_label("CONTEXT & OFFLOAD"),
        ctx_slider(state, params)
    ]
    .spacing(theme::SPACE_MD);
    if let Some(layers) = gpu_layers_slider(state) {
        section = section.push(layers);
    }
    section
        .push(
            row![
                column![
                    text("max_tokens").size(12).color(theme::p().text_secondary),
                    text_input("auto", &state.studio.max_tokens_input)
                        .on_input(UiMessage::MaxTokensInputChanged)
                        .size(12)
                        .padding([6, 8])
                        .style(theme::studio_text_input),
                ]
                .spacing(6),
                column![
                    text("seed").size(12).color(theme::p().text_secondary),
                    text_input("random", &state.studio.seed_input)
                        .on_input(UiMessage::SeedInputChanged)
                        .size(12)
                        .padding([6, 8])
                        .style(theme::studio_text_input),
                ]
                .spacing(6),
            ]
            .spacing(theme::SPACE_SM),
        )
        .into()
}
