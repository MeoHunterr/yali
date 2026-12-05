use iced::widget::{
    column, container, pick_list, row, scrollable, slider, space, text, text_input,
};
use iced::{Center, Element, Fill, Font};
use yali_core::{GenerationParams, OffloadPlan};

use crate::icons::Icon;
use crate::message::{PromptPresetChoice, SamplingChoice, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{
    HEADER_HEIGHT, Tone, hairline_h, icon_button, section_label, text_button,
};

const DRAWER_WIDTH: f32 = 280.0;
const MIN_CTX: u32 = 512;
const DEFAULT_CTX_CEILING: u32 = 32_768;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let header = container(
        row![
            text("Inspector").size(13).font(theme::SEMIBOLD),
            space::horizontal(),
            icon_button(
                Icon::XClose,
                "Close inspector",
                Some(UiMessage::ToggleInspector)
            ),
        ]
        .align_y(Center),
    )
    .height(HEADER_HEIGHT - 1.0)
    .padding([0.0, theme::SPACE_MD])
    .center_y(HEADER_HEIGHT - 1.0);

    let body = column![
        prompt_section(state),
        hairline_h(),
        sampling_section(state),
        hairline_h(),
        runtime_section(state),
    ]
    .spacing(theme::SPACE_LG)
    .padding(theme::SPACE_LG);

    container(
        column![
            header,
            hairline_h(),
            scrollable(body)
                .height(Fill)
                .style(theme::studio_scrollable)
        ]
        .height(Fill),
    )
    .width(DRAWER_WIDTH)
    .height(Fill)
    .style(theme::shell)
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
            .style(theme::studio_pick_list),
        icon_button(Icon::Trash, "Delete custom entry", delete),
    ]
    .spacing(4)
    .align_y(Center)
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
        text_input(
            "You are a helpful assistant…",
            &state.studio.system_prompt_input
        )
        .on_input(UiMessage::SystemPromptChanged)
        .size(12.5)
        .padding([7, 10])
        .style(theme::studio_text_input),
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
            text(name).size(12).color(theme::TEXT_SECONDARY),
            space::horizontal(),
            text(value)
                .size(11.5)
                .font(Font::MONOSPACE)
                .color(theme::TEXT_PRIMARY),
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
        slider(MIN_CTX..=ceiling, value, |v: u32| {
            UiMessage::CtxSizeInputChanged(v.to_string())
        })
        .step(256u32)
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
            total_layers: gguf.block_count,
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
                    text("max_tokens").size(12).color(theme::TEXT_SECONDARY),
                    text_input("auto", &state.studio.max_tokens_input)
                        .on_input(UiMessage::MaxTokensInputChanged)
                        .size(12)
                        .padding([6, 8])
                        .style(theme::studio_text_input),
                ]
                .spacing(6),
                column![
                    text("seed").size(12).color(theme::TEXT_SECONDARY),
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
