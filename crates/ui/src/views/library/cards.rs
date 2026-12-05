use iced::widget::{column, container, progress_bar, row, slider, space, text};
use iced::{Center, Color, Element, Fill, Font};
use yali_core::{GgufMetadata, ModelDescriptor, OffloadPlan};

use crate::icons::{Icon, icon};
use crate::layout_state::model_badge;
use crate::message::{UiMessage, format_bytes_gib};
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{
    Tone, empty_state, hairline_h, icon_button, icon_label_button, icon_tag, section_label, tag,
};

pub(crate) fn installed_models(state: &AppState) -> Element<'_, UiMessage> {
    if state.models.is_empty() {
        return empty_state(
            Icon::Folder,
            "No models yet",
            "Download a GGUF from Model Search, register a local file below, or connect an Ollama / OpenAI endpoint in Settings.",
        );
    }
    let mut rows = column![].width(Fill);
    for (idx, model) in state.models.iter().enumerate() {
        if idx > 0 {
            rows = rows.push(hairline_h());
        }
        rows = rows.push(model_row(state, model));
    }
    column![section_label("INSTALLED MODELS"), rows]
        .spacing(theme::SPACE_SM)
        .width(Fill)
        .into()
}

fn model_row<'a>(state: &'a AppState, model: &'a ModelDescriptor) -> Element<'a, UiMessage> {
    let mut body = column![
        model_header(state, model),
        text(&model.location)
            .size(11)
            .font(Font::MONOSPACE)
            .color(theme::TEXT_MUTED),
    ]
    .spacing(6);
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
        body = body.push(offload_controls(&model.id, gguf, plan, state));
    }
    container(body).width(Fill).padding([14, 0]).into()
}

fn model_header<'a>(state: &'a AppState, model: &'a ModelDescriptor) -> Element<'a, UiMessage> {
    let is_active = state.active_model_id.as_deref() == Some(model.id.as_str());
    let mut top = row![
        icon(
            Icon::Cpu,
            theme::ICON_MD,
            if is_active {
                theme::ACCENT
            } else {
                theme::TEXT_MUTED
            }
        ),
        text(&model.display_name)
            .size(13.5)
            .font(theme::SEMIBOLD)
            .color(theme::TEXT_PRIMARY),
        tag(model_badge(model), theme::TEXT_SECONDARY),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);
    if model.supports_reasoning {
        top = top.push(icon_tag(Icon::Sparkles, "Reasoning", theme::TEXT_SECONDARY));
    }
    if model.is_vision_capable() {
        top = top.push(icon_tag(Icon::Eye, "Vision", theme::TEXT_SECONDARY));
    }
    let use_btn = if is_active {
        icon_label_button(Icon::Check, "Active", Tone::Ghost, None)
    } else {
        icon_label_button(
            Icon::Chat,
            "Use in chat",
            Tone::Subtle,
            Some(UiMessage::UseModelInChat(model.id.clone())),
        )
    };
    top.push(space::horizontal())
        .push(use_btn)
        .push(icon_button(
            Icon::Trash,
            "Remove model",
            Some(UiMessage::DeleteModel(model.id.clone())),
        ))
        .into()
}

fn offload_controls<'a>(
    model_id: &'a str,
    gguf: &'a GgufMetadata,
    plan: OffloadPlan,
    state: &'a AppState,
) -> Element<'a, UiMessage> {
    let meta_line = format!(
        "{} · {} · {:.2}B params · {} layers · {} ctx · {}",
        gguf.architecture,
        gguf.quantization,
        gguf.parameter_count as f64 / 1e9,
        gguf.block_count,
        gguf.context_length,
        format_bytes_gib(gguf.file_size_bytes),
    );
    let (fit_label, fit_color) = classify_vram_fit(plan, state);
    let free_vram = state.hardware.as_ref().map_or(0, |h| h.free_vram_bytes());
    let vram_ratio = if free_vram == 0 {
        0.0
    } else {
        (plan.estimated_vram_bytes as f64 / free_vram as f64).clamp(0.0, 1.0) as f32
    };
    let id_for_change = model_id.to_owned();
    let layer_slider = slider(0..=plan.total_layers, plan.n_gpu_layers, move |n| {
        UiMessage::ModelGpuLayersChanged {
            model_id: id_for_change.clone(),
            n_gpu_layers: n,
        }
    })
    .on_release(UiMessage::CommitModelGpuLayers(model_id.to_owned()))
    .style(theme::studio_slider);

    column![
        text(meta_line).size(12).color(theme::TEXT_SECONDARY),
        row![
            text!("n_gpu_layers {} / {}", plan.n_gpu_layers, plan.total_layers)
                .size(11.5)
                .font(Font::MONOSPACE)
                .color(theme::TEXT_PRIMARY),
            container(layer_slider).width(Fill),
            progress_bar(0.0..=1.0, vram_ratio)
                .length(56)
                .girth(3)
                .style(theme::studio_progress_bar(fit_color)),
            text!("{} VRAM", format_bytes_gib(plan.estimated_vram_bytes))
                .size(11.5)
                .font(Font::MONOSPACE)
                .color(theme::TEXT_SECONDARY),
            text(fit_label).size(11.5).color(fit_color),
        ]
        .spacing(theme::SPACE_MD)
        .align_y(Center),
    ]
    .spacing(6)
    .into()
}

fn classify_vram_fit(plan: OffloadPlan, state: &AppState) -> (&'static str, Color) {
    let free_vram = state.hardware.as_ref().map_or(0, |h| h.free_vram_bytes());
    if plan.fits_entirely_in_vram {
        ("Full VRAM fit", theme::SUCCESS)
    } else if plan.n_gpu_layers == 0 {
        ("CPU only", theme::TEXT_MUTED)
    } else if free_vram > 0 && plan.estimated_vram_bytes > free_vram {
        ("Exceeds free VRAM", theme::DANGER)
    } else {
        ("Partial offload", theme::WARNING)
    }
}
