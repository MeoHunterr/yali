use iced::widget::{column, container, progress_bar, row, slider};
use iced::{Center, Color, Element, Fill, Font, Length};
use yali_core::{GgufMetadata, OffloadPlan};

use crate::message::{UiMessage, format_bytes_gib};
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{single_line, split_row, wrapped};

pub(super) fn offload_controls<'a>(
    model_id: &'a str,
    gguf: &'a GgufMetadata,
    plan: OffloadPlan,
    state: &'a AppState,
) -> Element<'a, UiMessage> {
    let pal = theme::p();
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
    let free_vram = state
        .hardware
        .as_ref()
        .map_or(0, yali_core::HardwareProfile::primary_free_vram_bytes);
    let vram_ratio = if free_vram == 0 {
        0.0
    } else {
        (plan.estimated_vram_bytes as f64 / free_vram as f64).clamp(0.0, 1.0) as f32
    };
    column![
        split_row(
            wrapped(meta_line).size(12).color(pal.text_secondary),
            single_line(fit_label)
                .size(11.5)
                .font(theme::SEMIBOLD)
                .color(fit_color),
        ),
        layer_row(model_id, plan, fit_color, vram_ratio),
    ]
    .spacing(6)
    .into()
}

fn layer_row(
    model_id: &str,
    plan: OffloadPlan,
    fit_color: Color,
    vram_ratio: f32,
) -> Element<'static, UiMessage> {
    let pal = theme::p();
    let id_for_change = model_id.to_owned();
    let layer_slider = slider(0..=plan.total_layers, plan.n_gpu_layers, move |n| {
        UiMessage::ModelGpuLayersChanged {
            model_id: id_for_change.clone(),
            n_gpu_layers: n,
        }
    })
    .on_release(UiMessage::CommitModelGpuLayers(model_id.to_owned()))
    .style(theme::studio_slider);
    row![
        single_line(format!(
            "n_gpu_layers {} / {}",
            plan.n_gpu_layers, plan.total_layers
        ))
        .size(11.5)
        .font(Font::MONOSPACE)
        .color(pal.text),
        container(layer_slider).width(Fill),
        progress_bar(0.0..=1.0, vram_ratio)
            .length(Length::Fixed(56.0))
            .girth(4)
            .style(theme::studio_progress_bar(fit_color)),
        single_line(format!(
            "{} VRAM",
            format_bytes_gib(plan.estimated_vram_bytes)
        ))
        .size(11.5)
        .font(Font::MONOSPACE)
        .color(pal.text_secondary),
    ]
    .spacing(theme::SPACE_MD)
    .align_y(Center)
    .into()
}

fn classify_vram_fit(plan: OffloadPlan, state: &AppState) -> (&'static str, Color) {
    let free_vram = state
        .hardware
        .as_ref()
        .map_or(0, yali_core::HardwareProfile::primary_free_vram_bytes);
    if plan.fits_entirely_in_vram {
        ("Full VRAM fit", theme::SUCCESS)
    } else if plan.n_gpu_layers == 0 {
        ("CPU only", theme::p().text_muted)
    } else if free_vram > 0 && plan.estimated_vram_bytes > free_vram {
        ("Exceeds free VRAM", theme::DANGER)
    } else {
        ("Partial offload", theme::WARNING)
    }
}
