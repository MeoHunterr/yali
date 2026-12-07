use iced::widget::{button, column, progress_bar, row};
use iced::{Center, Element, Fill, Font};
use yali_core::KvCacheQuant;

use crate::icons::{Icon, icon};
use crate::message::{SettingsAction, UiMessage};
use crate::settings_types::MemoryGuardrailMode;
use crate::state::AppState;
use crate::theme;
use crate::views::resources::{device_title, meters};
use crate::views::settings::{setting_toggle, studio_input};
use crate::views::widgets::{
    Tone, card, labeled_field, single_line, split_row, status_pill, text_button, wrapped,
};

pub(crate) fn hardware_threads_card(state: &AppState) -> Element<'_, UiMessage> {
    let mut body = column![detected_hardware_summary(state)].spacing(theme::SPACE_MD);
    let thread_badge = match state.settings.cpu_threads {
        Some(n) => status_pill(format!("--threads {n}"), theme::p().accent),
        None => status_pill("Auto threads", theme::p().text_muted),
    };
    let thread_row = split_row(
        studio_input(
            "Auto (leave blank) or integer thread count",
            &state.settings_ui.cpu_threads_input,
            |v| UiMessage::Settings(SettingsAction::CpuThreadsInputChanged(v)),
        )
        .on_submit(UiMessage::Settings(SettingsAction::CommitCpuThreads)),
        row![
            text_button(
                "Auto",
                Tone::Ghost,
                Some(UiMessage::Settings(SettingsAction::SetCpuThreadsAuto)),
            ),
            text_button(
                "Apply",
                Tone::Primary,
                Some(UiMessage::Settings(SettingsAction::CommitCpuThreads)),
            ),
        ]
        .spacing(theme::SPACE_SM),
    );
    body = body.push(labeled_field(
        "llama-server CPU thread override (--threads N)",
        thread_row,
    ));

    card("Detected GPU & CPU", Some(thread_badge), body)
}

fn detected_hardware_summary(state: &AppState) -> Element<'_, UiMessage> {
    let Some(hw) = &state.hardware else {
        return wrapped("Probing GPU VRAM, system RAM, and CPU core topology…")
            .size(12)
            .color(theme::p().text_muted)
            .into();
    };
    let mut col = column![
        row![
            icon(Icon::Cpu, theme::ICON_MD, theme::p().accent),
            wrapped(format!("{} · {} CPU cores", device_title(hw), hw.cpu_cores))
                .size(13)
                .font(theme::SEMIBOLD),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center),
    ]
    .spacing(theme::SPACE_SM);
    for m in meters(hw) {
        let tint = if m.ratio() < 0.9 {
            theme::SUCCESS
        } else {
            theme::WARNING
        };
        col = col.push(
            column![
                split_row(
                    single_line(m.label)
                        .size(12)
                        .font(theme::SEMIBOLD)
                        .color(theme::p().text_secondary),
                    single_line(m.summary()).size(12).font(Font::MONOSPACE),
                ),
                progress_bar(0.0..=1.0, m.ratio())
                    .length(Fill)
                    .girth(6)
                    .style(theme::studio_progress_bar(tint)),
            ]
            .spacing(4),
        );
    }
    col.into()
}

pub(crate) fn vram_saver_card(state: &AppState) -> Element<'_, UiMessage> {
    let mut kv_row = row![].spacing(6).align_y(Center);
    for quant in [KvCacheQuant::F16, KvCacheQuant::Q8_0, KvCacheQuant::Q4_0] {
        let active = state.settings.default_kv_cache_quant == quant;
        kv_row = kv_row.push(
            button(single_line(quant.label()).size(12).font(Font::MONOSPACE))
                .padding([6, 12])
                .style(theme::chip_button(active))
                .on_press(UiMessage::Settings(SettingsAction::SetDefaultKvCacheQuant(
                    quant,
                ))),
        );
    }

    card(
        "VRAM Saver Defaults",
        None,
        column![
            setting_toggle(
                state.settings.default_flash_attention,
                "Flash Attention (--flash-attn on)",
                "Reduces KV-cache VRAM overhead and unlocks Q8_0/Q4_0 KV quantization.",
                |v| UiMessage::Settings(SettingsAction::SetDefaultFlashAttention(v)),
            ),
            labeled_field("Default KV cache quantization", kv_row.wrap()),
        ]
        .spacing(theme::SPACE_MD),
    )
}

pub(crate) fn memory_guardrail_card(state: &AppState) -> Element<'_, UiMessage> {
    let mut options = column![].spacing(6);
    for mode in MemoryGuardrailMode::ALL {
        let active = state.settings.memory_guardrail == mode;
        options = options.push(
            button(
                column![
                    single_line(mode.label()).size(13).font(theme::SEMIBOLD),
                    wrapped(mode.hint()).size(11.5).color(theme::p().text_muted),
                ]
                .spacing(2),
            )
            .width(Fill)
            .padding([9, 12])
            .style(theme::list_item_button(active))
            .on_press(UiMessage::Settings(SettingsAction::SetMemoryGuardrail(
                mode,
            ))),
        );
    }

    card(
        "Memory Overload Guardrail",
        Some(status_pill(
            state.settings.memory_guardrail.label(),
            theme::p().accent,
        )),
        options,
    )
}
