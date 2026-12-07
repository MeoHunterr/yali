use iced::widget::{button, column, container, row, slider, space, text, text_input};
use iced::{Center, Element, Font, Length};
use yali_core::{GenerationParams, OffloadPlan};

use crate::message::UiMessage;
use crate::state::AppState;
use crate::studio_sampling::{CTX_PRESETS, CTX_SLIDER_STEP, MIN_CTX_SIZE, effective_ctx_ceiling};
use crate::theme;
use crate::views::chat::inspector::value_row;
use crate::views::widgets::{section_label, single_line};

pub(super) fn runtime_section(state: &AppState) -> Element<'_, UiMessage> {
    let params = state.active_params();
    let mut section = column![
        section_label("CONTEXT & OFFLOAD"),
        ctx_controls(state, params),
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

fn ctx_controls<'a>(state: &'a AppState, params: &GenerationParams) -> Element<'a, UiMessage> {
    let model_ctx = state
        .active_model()
        .and_then(|m| m.gguf.as_ref())
        .map(|g| g.context_length);
    let ceiling = effective_ctx_ceiling(model_ctx, params.context_length);
    let value = params.context_length.clamp(MIN_CTX_SIZE, ceiling);
    let max_preset_ctx = model_ctx.unwrap_or(ceiling);

    let header = row![
        text("ctx_size").size(12).color(theme::p().text_secondary),
        space::horizontal(),
        container(
            text_input("4096", &state.studio.ctx_size_input)
                .on_input(UiMessage::CtxSizeInputChanged)
                .on_submit(UiMessage::CommitCtxSizeInput)
                .size(11.5)
                .font(Font::MONOSPACE)
                .padding([3, 6])
                .style(theme::studio_text_input),
        )
        .width(Length::Fixed(72.0)),
    ]
    .align_y(Center);

    let presets = row(CTX_PRESETS.into_iter().map(|(label, tokens)| {
        let active = params.context_length == tokens;
        let allowed = tokens <= max_preset_ctx;
        button(single_line(label).size(10.5).font(theme::SEMIBOLD))
            .padding([3, 7])
            .style(theme::chip_button(active))
            .on_press_maybe(allowed.then_some(UiMessage::SelectCtxSizePreset(tokens)))
            .into()
    }))
    .spacing(4)
    .wrap();

    column![
        header,
        slider(
            MIN_CTX_SIZE..=ceiling,
            value,
            UiMessage::CtxSizeSliderChanged
        )
        .step(CTX_SLIDER_STEP)
        .on_release(UiMessage::CommitGenerationParams)
        .style(theme::studio_slider),
        presets,
    ]
    .spacing(6)
    .into()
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
