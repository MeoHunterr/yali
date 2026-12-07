use std::path::Path;

use iced::widget::{checkbox, column, container, row};
use iced::{Center, Element, Fill, Font};
use yali_core::{BackendKind, KvCacheQuant, ModelDescriptor, OffloadPlan};

use crate::icons::{Icon, icon};
use crate::layout_state::model_badge;
use crate::message::{FilePickerTarget, PendingConfirm, UiMessage};
use crate::state::AppState;
use crate::theme;
use crate::views::library::offload::offload_controls;
use crate::views::widgets::{
    Tone, card, count_pill, elide_middle, empty_state, hairline_h, icon_button, icon_label_button,
    icon_tag, single_line, split_row, tag, text_button, wrapped,
};

pub(crate) fn installed_models(state: &AppState) -> Element<'_, UiMessage> {
    let import_tone = if state.layout.import_gguf_open {
        Tone::Primary
    } else {
        Tone::Subtle
    };
    let header_actions = row![
        count_pill(state.models.len().to_string()),
        icon_label_button(
            Icon::Plus,
            "Import GGUF",
            import_tone,
            Some(UiMessage::ToggleImportGguf),
        ),
        icon_label_button(
            Icon::Folder,
            "Scan folder…",
            Tone::Subtle,
            Some(UiMessage::OpenFilePicker(
                FilePickerTarget::ScanModelsFolder
            )),
        ),
        icon_button(
            Icon::Refresh,
            "Re-scan local models & metadata",
            Some(UiMessage::ResyncLibraryModels),
        ),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);
    let drop_tip = wrapped("Tip: Drag & drop any .gguf file onto this window")
        .size(11.5)
        .color(theme::p().text_muted);
    if state.models.is_empty() {
        return card(
            "Installed Models",
            Some(header_actions.into()),
            column![
                empty_state(
                    Icon::Folder,
                    "No models yet",
                    "Download a GGUF from Model Search, scan a folder, click + Import GGUF, or connect Ollama / OpenAI in Settings.",
                ),
                drop_tip,
            ]
            .spacing(theme::SPACE_SM),
        );
    }
    let mut rows = column![drop_tip].spacing(4).width(Fill);
    for (idx, model) in state.models.iter().enumerate() {
        if idx > 0 {
            rows = rows.push(hairline_h());
        }
        rows = rows.push(model_row(state, model));
    }
    card("Installed Models", Some(header_actions.into()), rows)
}

fn model_row<'a>(state: &'a AppState, model: &'a ModelDescriptor) -> Element<'a, UiMessage> {
    let mut body = column![
        model_header(state, model),
        wrapped(&model.location)
            .size(11)
            .font(Font::MONOSPACE)
            .color(theme::p().text_muted),
        capability_editor_row(model),
    ]
    .spacing(6);
    if let Some(gguf) = &model.gguf {
        let is_active = state.active_model_id.as_deref() == Some(model.id.as_str());
        let plan = if is_active && let Some((live_plan, _)) = state.active_model_vram_estimate() {
            live_plan
        } else {
            state
                .offload_plans
                .get(&model.id)
                .copied()
                .unwrap_or(OffloadPlan {
                    n_gpu_layers: 0,
                    total_layers: gguf.block_count.saturating_add(1),
                    estimated_vram_bytes: 0,
                    fits_entirely_in_vram: false,
                })
        };
        body = body.push(offload_controls(&model.id, gguf, plan, state));
    }
    container(body).width(Fill).padding([12, 0]).into()
}

fn capability_editor_row(model: &ModelDescriptor) -> Element<'_, UiMessage> {
    let id_reason = model.id.clone();
    let id_vision = model.id.clone();
    let toggles = row![
        checkbox(model.supports_reasoning)
            .label("Reasoning / Thinking")
            .size(15)
            .text_size(12)
            .style(theme::studio_checkbox)
            .on_toggle(move |enabled| UiMessage::ToggleModelReasoning {
                model_id: id_reason.clone(),
                enabled,
            }),
        checkbox(model.is_vision_capable())
            .label("Vision")
            .size(15)
            .text_size(12)
            .style(theme::studio_checkbox)
            .on_toggle(move |enabled| UiMessage::ToggleModelVision {
                model_id: id_vision.clone(),
                enabled,
            }),
    ]
    .spacing(theme::SPACE_LG)
    .align_y(Center);

    if model.backend != BackendKind::LlamaServerLocal {
        return toggles.into();
    }
    split_row(toggles, mmproj_picker_controls(model))
}

fn mmproj_picker_controls(model: &ModelDescriptor) -> Element<'_, UiMessage> {
    let mmproj_label = model
        .mmproj_path
        .as_deref()
        .and_then(|p| Path::new(p).file_name().and_then(|n| n.to_str()))
        .map_or_else(
            || "mmproj: none".to_owned(),
            |name| format!("mmproj: {}", elide_middle(name, 26)),
        );
    let mut controls = row![
        single_line(mmproj_label)
            .size(11.5)
            .font(Font::MONOSPACE)
            .color(theme::p().text_secondary),
        icon_label_button(
            Icon::Folder,
            "Browse…",
            Tone::Subtle,
            Some(UiMessage::OpenFilePicker(FilePickerTarget::ModelMmproj {
                model_id: model.id.clone(),
            })),
        ),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    if model.mmproj_path.is_some() {
        controls = controls.push(text_button(
            "Clear",
            Tone::Ghost,
            Some(UiMessage::ClearModelMmproj(model.id.clone())),
        ));
    }
    controls.into()
}

fn model_header<'a>(state: &'a AppState, model: &'a ModelDescriptor) -> Element<'a, UiMessage> {
    let pal = theme::p();
    let is_active = state.active_model_id.as_deref() == Some(model.id.as_str());
    let mut tags = row![tag(model_badge(model), pal.text_secondary)]
        .spacing(6)
        .align_y(Center);
    if model.supports_reasoning {
        tags = tags.push(icon_tag(Icon::Sparkles, "Reasoning", theme::WARNING));
    }
    if model.is_vision_capable() {
        tags = tags.push(icon_tag(Icon::Eye, "Vision", pal.text_secondary));
    }
    if is_active && state.active_params().kv_cache_quant != KvCacheQuant::F16 {
        let kv_label = format!("{} KV", state.active_params().kv_cache_quant.label());
        tags = tags.push(tag(kv_label, theme::SUCCESS));
    }
    let cpu_tint = if is_active {
        pal.accent
    } else {
        pal.text_muted
    };
    let info = column![
        row![
            icon(Icon::Cpu, theme::ICON_MD, cpu_tint),
            wrapped(&model.display_name)
                .size(13.5)
                .font(theme::SEMIBOLD)
                .color(pal.text),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
        tags.wrap(),
    ]
    .spacing(6);

    let controls = model_header_controls(state, model, is_active);
    split_row(info, controls)
}

fn model_header_controls<'a>(
    state: &'a AppState,
    model: &'a ModelDescriptor,
    is_active: bool,
) -> Element<'a, UiMessage> {
    let confirming_delete =
        state.pending_confirm.as_ref() == Some(&PendingConfirm::DeleteModel(model.id.clone()));
    if confirming_delete {
        return row![
            text_button(
                "Confirm?",
                Tone::Danger,
                Some(UiMessage::DeleteModel(model.id.clone())),
            ),
            text_button("Cancel", Tone::Ghost, Some(UiMessage::CancelConfirm)),
        ]
        .spacing(4)
        .align_y(Center)
        .into();
    }
    let (btn_icon, btn_label, btn_msg) = if is_active {
        (Icon::Eject, "Eject", UiMessage::EjectModel)
    } else {
        (
            Icon::Chat,
            "Use in chat",
            UiMessage::UseModelInChat(model.id.clone()),
        )
    };
    row![
        icon_label_button(btn_icon, btn_label, Tone::Subtle, Some(btn_msg)),
        icon_button(
            Icon::Trash,
            "Remove model",
            Some(UiMessage::RequestConfirm(PendingConfirm::DeleteModel(
                model.id.clone()
            ))),
        )
    ]
    .spacing(4)
    .align_y(Center)
    .into()
}
