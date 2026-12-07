use iced::widget::{button, checkbox, column, container, row, text};
use iced::{Center, Element, Fill, Font};
use yali_core::KvCacheQuant;

use crate::icons::{Icon, icon};
use crate::message::{UiMessage, format_bytes_gib};
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{section_label, single_line, split_row, wrapped};

pub(crate) fn vram_saver_section(state: &AppState) -> Element<'_, UiMessage> {
    let pal = theme::p();
    let params = state.active_params();
    let fa_effective = params.effective_flash_attention();
    let kv_quant = params.kv_cache_quant;

    let fa_toggle = checkbox(fa_effective)
        .label("Flash Attention")
        .size(15)
        .text_size(12.5)
        .style(theme::studio_checkbox)
        .on_toggle(UiMessage::SetFlashAttention);

    let kv_pills = row(KvCacheQuant::ALL.into_iter().map(|opt| {
        let active = kv_quant == opt;
        button(single_line(opt.label()).size(11.5).font(theme::SEMIBOLD))
            .padding([4, 9])
            .style(theme::chip_button(active))
            .on_press(UiMessage::SetKvCacheQuant(opt))
            .into()
    }))
    .spacing(6)
    .align_y(Center);

    let mut body = column![
        section_label("VRAM SAVER (FLASH ATTN + KV CACHE)"),
        fa_toggle,
        column![
            single_line("KV Cache").size(12).color(pal.text_secondary),
            kv_pills,
        ]
        .spacing(6),
    ]
    .spacing(theme::SPACE_SM);

    if kv_quant.requires_flash_attention() {
        body = body.push(
            wrapped("Quantized KV cache auto-enables Flash Attention.")
                .size(11)
                .color(pal.text_muted),
        );
    }

    if let Some(badge) = live_vram_badge(state) {
        body = body.push(badge);
    }

    body.into()
}

fn live_vram_badge(state: &AppState) -> Option<Element<'_, UiMessage>> {
    let (plan, savings_bytes) = state.active_model_vram_estimate()?;
    let pal = theme::p();
    let free_vram = state
        .hardware
        .as_ref()
        .map_or(0, yali_core::HardwareProfile::primary_free_vram_bytes);
    let (tint, fit_status, primary_label) = format_vram_summary(&plan, free_vram);

    let mut content = column![split_row(
        row![
            icon(Icon::Cpu, 12.0, tint),
            single_line(primary_label)
                .size(11.5)
                .font(Font::MONOSPACE)
                .color(tint),
        ]
        .spacing(5)
        .align_y(Center),
        single_line(fit_status)
            .size(10.5)
            .font(theme::SEMIBOLD)
            .color(tint),
    )]
    .spacing(3);

    if savings_bytes >= 1024 * 1024 {
        content = content.push(
            text!("Saves ~{} vs FP16 KV", format_bytes_gib(savings_bytes))
                .size(10.5)
                .font(Font::MONOSPACE)
                .color(pal.text_secondary),
        );
    }

    Some(
        container(content)
            .width(Fill)
            .padding([6, 9])
            .style(theme::pill(tint))
            .into(),
    )
}

fn format_vram_summary(
    plan: &yali_core::OffloadPlan,
    free_vram: u64,
) -> (iced::Color, &'static str, String) {
    let tint = if plan.fits_entirely_in_vram {
        theme::SUCCESS
    } else if free_vram > 0 && plan.estimated_vram_bytes > free_vram {
        theme::DANGER
    } else {
        theme::WARNING
    };
    let fit_status = if plan.fits_entirely_in_vram {
        "Fits"
    } else if plan.n_gpu_layers == 0 {
        "CPU"
    } else {
        "Partial"
    };
    let primary_label = if free_vram > 0 {
        format!(
            "Est. {} / {}",
            format_bytes_gib(plan.estimated_vram_bytes),
            format_bytes_gib(free_vram)
        )
    } else {
        format!("Est. {} VRAM", format_bytes_gib(plan.estimated_vram_bytes))
    };
    (tint, fit_status, primary_label)
}
