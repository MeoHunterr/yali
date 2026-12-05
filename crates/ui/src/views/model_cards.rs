use iced::Font;
use iced::widget::{button, column, container, row, slider, space, text};
use iced::{Center, Color, Element, Fill};
use yali_core::{GgufMetadata, ModelDescriptor, OffloadPlan};

use crate::message::{UiMessage, format_bytes_gib};
use crate::state::AppState;
use crate::theme;

pub(crate) fn render_registered_models(state: &AppState) -> Element<'_, UiMessage> {
    if state.models.is_empty() {
        return container(
            text("No models registered yet. Add a .gguf file or sync a remote endpoint above.")
                .size(12.5)
                .color(theme::TEXT_MUTED),
        )
        .width(Fill)
        .padding(theme::SPACE_MD)
        .style(theme::surface_card)
        .into();
    }

    let cards = state
        .models
        .iter()
        .map(|model| render_model_card(state, model));

    column![
        text!("Registered Models ({})", state.models.len())
            .size(14)
            .color(theme::TEXT_PRIMARY),
        column(cards).spacing(theme::SPACE_SM),
    ]
    .spacing(theme::SPACE_SM)
    .width(Fill)
    .into()
}

fn render_model_card<'a>(
    state: &'a AppState,
    model: &'a ModelDescriptor,
) -> Element<'a, UiMessage> {
    let top = render_model_card_header(state, model);
    let mut body = column![
        top,
        text(&model.location)
            .size(11.5)
            .font(Font::MONOSPACE)
            .color(theme::TEXT_MUTED),
    ]
    .spacing(theme::SPACE_XS);

    if let Some(gguf) = &model.gguf {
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
        body = body.push(render_gguf_offload_controls(&model.id, gguf, plan, state));
    }

    container(body)
        .width(Fill)
        .padding(theme::SPACE_MD)
        .style(theme::surface_card)
        .into()
}

fn render_model_card_header<'a>(
    state: &'a AppState,
    model: &'a ModelDescriptor,
) -> Element<'a, UiMessage> {
    let is_active = state.active_model_id.as_deref() == Some(model.id.as_str());
    let backend_badge = container(text(model.backend.to_string()).size(11))
        .padding([2, 8])
        .style(theme::pill_badge(theme::ACCENT));

    let mut top = row![
        text(&model.display_name)
            .size(14)
            .color(theme::TEXT_PRIMARY),
        backend_badge,
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    if model.supports_reasoning {
        top = top.push(
            container(text("Reasoning").size(11))
                .padding([2, 8])
                .style(theme::pill_badge(theme::WARNING)),
        );
    }
    if model.is_vision_capable() {
        top = top.push(
            container(text("Vision").size(11))
                .padding([2, 8])
                .style(theme::pill_badge(theme::SUCCESS)),
        );
    }

    let use_btn = button(
        text(if is_active {
            "Active ✓"
        } else {
            "Use in Chat"
        })
        .size(12),
    )
    .padding([5, 10])
    .style(if is_active {
        theme::primary_button
    } else {
        theme::subtle_button
    })
    .on_press(UiMessage::UseModelInChat(model.id.clone()));

    let del_btn = button(text("Remove").size(12))
        .padding([5, 10])
        .style(theme::danger_button)
        .on_press(UiMessage::DeleteModel(model.id.clone()));

    top.push(space::horizontal())
        .push(use_btn)
        .push(del_btn)
        .into()
}

fn render_gguf_offload_controls<'a>(
    model_id: &'a str,
    gguf: &'a GgufMetadata,
    plan: OffloadPlan,
    state: &'a AppState,
) -> Element<'a, UiMessage> {
    let meta_line = format!(
        "arch: {} · quant: {} · {:.2}B params · {} layers · {} ctx · {}",
        gguf.architecture,
        gguf.quantization,
        gguf.parameter_count as f64 / 1e9,
        gguf.block_count,
        gguf.context_length,
        format_bytes_gib(gguf.file_size_bytes),
    );
    let (fit_label, fit_color) = classify_vram_fit(plan, state);
    let id_for_change = model_id.to_owned();
    let layer_slider = slider(0..=plan.total_layers, plan.n_gpu_layers, move |n| {
        UiMessage::ModelGpuLayersChanged {
            model_id: id_for_change.clone(),
            n_gpu_layers: n,
        }
    })
    .on_release(UiMessage::CommitModelGpuLayers(model_id.to_owned()))
    .style(theme::studio_slider);

    let layer_label = format!(
        "n_gpu_layers: {} / {}",
        plan.n_gpu_layers, plan.total_layers
    );
    container(
        column![
            text(meta_line).size(12).color(theme::TEXT_SECONDARY),
            row![
                text(layer_label)
                    .size(12)
                    .font(Font::MONOSPACE)
                    .color(theme::TEXT_PRIMARY),
                text!("Est. VRAM: {}", format_bytes_gib(plan.estimated_vram_bytes))
                    .size(12)
                    .color(theme::TEXT_SECONDARY),
                space::horizontal(),
                container(text(fit_label).size(11))
                    .padding([2, 8])
                    .style(theme::pill_badge(fit_color)),
            ]
            .spacing(theme::SPACE_MD)
            .align_y(Center),
            layer_slider,
        ]
        .spacing(theme::SPACE_XS),
    )
    .width(Fill)
    .padding(theme::SPACE_SM)
    .style(theme::reasoning_panel)
    .into()
}

fn classify_vram_fit(plan: OffloadPlan, state: &AppState) -> (&'static str, Color) {
    let free_vram = state.hardware.as_ref().map_or(0, |h| h.free_vram_bytes());
    if plan.fits_entirely_in_vram {
        ("Full VRAM Fit", theme::SUCCESS)
    } else if plan.n_gpu_layers == 0 {
        ("CPU Only", theme::TEXT_MUTED)
    } else if free_vram > 0 && plan.estimated_vram_bytes > free_vram {
        ("Exceeds Free VRAM", theme::DANGER)
    } else {
        ("Partial GPU Offload", theme::WARNING)
    }
}
