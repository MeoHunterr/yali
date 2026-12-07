use iced::widget::{button, checkbox, column, container, progress_bar, row, slider, space, text};
use iced::{Center, Color, Element, Fill, Font};
use yali_core::{KvCacheQuant, OffloadPlan};

use crate::icons::{Icon, icon};
use crate::layout_state::model_badge;
use crate::message::{UiMessage, format_bytes_gib};
use crate::preload_state::PreloadDraft;
use crate::state::AppState;
use crate::studio_sampling::CTX_PRESETS;
use crate::theme;
use crate::views::widgets::{section_label, single_line, split_row, truncate};

pub(super) fn view(state: &AppState) -> Option<Element<'_, UiMessage>> {
    let draft = state.preload.draft.as_ref()?;
    let model = state.models.iter().find(|m| m.id == draft.model_id)?;
    let gguf = model.gguf.as_ref()?;
    let (plan, savings) = state.preload_vram_estimate()?;

    let title_row = split_row(
        column![
            section_label("PRE-LOAD CONFIGURATION"),
            row![
                icon(Icon::Cpu, 13.0, theme::WARNING),
                single_line(truncate(&model.display_name, 30))
                    .size(12.5)
                    .font(theme::SEMIBOLD)
                    .color(theme::p().text),
            ]
            .spacing(5)
            .align_y(Center),
        ]
        .spacing(2),
        container(text(model_badge(model)).size(10.5).font(Font::MONOSPACE))
            .padding([2, 7])
            .style(theme::neutral_pill),
    );

    let body = column![
        title_row,
        context_presets_row(draft.ctx_size, gguf.context_length),
        offload_slider_row(draft),
        kv_and_fa_row(draft),
        predicted_vram_bar(state, &plan, savings),
        load_model_button(),
    ]
    .spacing(theme::SPACE_SM)
    .width(Fill);

    Some(
        container(body)
            .width(Fill)
            .padding(theme::SPACE_SM)
            .style(theme::recessed_box)
            .into(),
    )
}

fn context_presets_row(current_ctx: u32, model_max_ctx: u32) -> Element<'static, UiMessage> {
    let pills = row(CTX_PRESETS.into_iter().map(|(label, tokens)| {
        let active = current_ctx == tokens;
        let allowed = tokens <= model_max_ctx.max(512);
        button(single_line(label).size(11).font(theme::SEMIBOLD))
            .padding([3, 8])
            .style(theme::chip_button(active))
            .on_press_maybe(allowed.then_some(UiMessage::PreloadCtxSelected(tokens)))
            .into()
    }))
    .spacing(5)
    .align_y(Center);

    column![
        split_row(
            single_line("Context length")
                .size(11.5)
                .color(theme::p().text_secondary),
            single_line(format!("{current_ctx} / {model_max_ctx} max"))
                .size(11)
                .font(Font::MONOSPACE)
                .color(theme::p().text_muted),
        ),
        pills,
    ]
    .spacing(4)
    .into()
}

fn offload_slider_row(draft: &PreloadDraft) -> Element<'static, UiMessage> {
    column![
        split_row(
            single_line("GPU Offload (n_gpu_layers)")
                .size(11.5)
                .color(theme::p().text_secondary),
            single_line(format!("{} / {}", draft.n_gpu_layers, draft.total_layers))
                .size(11)
                .font(Font::MONOSPACE)
                .color(theme::p().text),
        ),
        slider(
            0..=draft.total_layers,
            draft.n_gpu_layers,
            UiMessage::PreloadGpuLayersChanged
        )
        .style(theme::studio_slider),
    ]
    .spacing(4)
    .into()
}

fn kv_and_fa_row(draft: &PreloadDraft) -> Element<'static, UiMessage> {
    let fa_effective = draft.flash_attention || draft.kv_cache_quant.requires_flash_attention();
    let kv_pills = row(KvCacheQuant::ALL.into_iter().map(|opt| {
        let active = draft.kv_cache_quant == opt;
        button(single_line(opt.label()).size(10.5).font(theme::SEMIBOLD))
            .padding([3, 7])
            .style(theme::chip_button(active))
            .on_press(UiMessage::PreloadKvCacheSelected(opt))
            .into()
    }))
    .spacing(4)
    .align_y(Center);

    let fa = checkbox(fa_effective)
        .label("Flash Attn")
        .size(14)
        .text_size(11.5)
        .style(theme::studio_checkbox)
        .on_toggle(UiMessage::PreloadFlashAttentionToggled);

    row![
        single_line("KV")
            .size(11.5)
            .color(theme::p().text_secondary),
        kv_pills,
        space::horizontal(),
        fa,
    ]
    .spacing(6)
    .align_y(Center)
    .into()
}

fn predicted_vram_bar(
    state: &AppState,
    plan: &OffloadPlan,
    savings_bytes: u64,
) -> Element<'static, UiMessage> {
    let free_vram = state
        .hardware
        .as_ref()
        .map_or(0, yali_core::HardwareProfile::primary_free_vram_bytes);
    let (tint, status) = classify_preload_fit(plan, free_vram);
    let ratio = if free_vram == 0 {
        0.0
    } else {
        (plan.estimated_vram_bytes as f64 / free_vram as f64).clamp(0.0, 1.0) as f32
    };
    let label = if free_vram > 0 {
        format!(
            "Predicted {} / {} free VRAM",
            format_bytes_gib(plan.estimated_vram_bytes),
            format_bytes_gib(free_vram),
        )
    } else {
        format!(
            "Predicted {} VRAM",
            format_bytes_gib(plan.estimated_vram_bytes)
        )
    };
    let mut col = column![
        split_row(
            single_line(label)
                .size(11)
                .font(Font::MONOSPACE)
                .color(theme::p().text_secondary),
            single_line(status)
                .size(11)
                .font(theme::SEMIBOLD)
                .color(tint),
        ),
        progress_bar(0.0..=1.0, ratio)
            .length(Fill)
            .girth(5)
            .style(theme::studio_progress_bar(tint)),
    ]
    .spacing(4);
    if savings_bytes >= 1024 * 1024 {
        col = col.push(
            text!("Saves ~{} vs FP16 KV", format_bytes_gib(savings_bytes))
                .size(10.5)
                .font(Font::MONOSPACE)
                .color(theme::p().text_muted),
        );
    }
    col.into()
}

fn classify_preload_fit(plan: &OffloadPlan, free_vram: u64) -> (Color, &'static str) {
    if plan.fits_entirely_in_vram {
        (theme::SUCCESS, "Full GPU fit")
    } else if free_vram > 0 && plan.estimated_vram_bytes > free_vram {
        (theme::DANGER, "Overflow")
    } else if plan.n_gpu_layers == 0 {
        (theme::p().text_muted, "CPU only")
    } else {
        (theme::WARNING, "Partial")
    }
}

fn load_model_button() -> Element<'static, UiMessage> {
    let fg = Color::from_rgb8(0x18, 0x12, 0x05);
    button(
        row![
            icon(Icon::Zap, 13.0, fg),
            single_line("Load Model").size(12.5).font(theme::BOLD),
        ]
        .spacing(6)
        .align_y(Center),
    )
    .width(Fill)
    .padding([8, 12])
    .style(theme::amber_primary_button)
    .on_press(UiMessage::ConfirmPreloadModel)
    .into()
}
