use iced::widget::{button, column, pick_list, row, space, text, toggler};
use iced::{Center, Element, Fill};
use yali_core::{HardwareProfile, ModelCapability};

use crate::icons::icon;
use crate::message::{HubSortOption, UiMessage, format_bytes_gib};
use crate::state::AppState;
use crate::theme;
use crate::views::hub::{ALL_CAPABILITIES, capability_meta};
use crate::views::widgets::{Tone, section_label, text_button};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let header = row![
        section_label("FILTERS"),
        space::horizontal(),
        text_button("Reset", Tone::Ghost, Some(UiMessage::HubClearFilters)),
    ]
    .align_y(Center)
    .padding([0.0, theme::SPACE_XS]);

    let fit = column![
        toggler(state.hub.fits_device_only)
            .label("Fits on this device")
            .size(16)
            .text_size(13)
            .on_toggle(UiMessage::HubFitsDeviceToggled),
        text(budget_line(state.hardware.as_ref()))
            .size(11)
            .color(theme::TEXT_MUTED),
    ]
    .spacing(6);

    let chips: Vec<Element<'_, UiMessage>> = ALL_CAPABILITIES
        .iter()
        .map(|cap| capability_chip(*cap, state.hub.capability_filter))
        .collect();
    let mut chip_rows = column![].spacing(6);
    let mut iter = chips.into_iter();
    while let Some(first) = iter.next() {
        let mut pair = row![first].spacing(6);
        if let Some(second) = iter.next() {
            pair = pair.push(second);
        }
        chip_rows = chip_rows.push(pair);
    }

    let sort = pick_list(
        HubSortOption::ALL,
        Some(HubSortOption(state.hub.sort_order)),
        UiMessage::HubSortChanged,
    )
    .width(Fill)
    .text_size(12.5)
    .padding([6, 10])
    .style(theme::studio_pick_list);

    column![
        header,
        column![fit].padding([0.0, theme::SPACE_XS]),
        column![section_label("CAPABILITIES"), chip_rows]
            .spacing(theme::SPACE_SM)
            .padding([0.0, theme::SPACE_XS]),
        column![section_label("SORT BY"), sort]
            .spacing(theme::SPACE_SM)
            .padding([0.0, theme::SPACE_XS]),
    ]
    .spacing(theme::SPACE_LG)
    .into()
}

fn budget_line(hardware: Option<&HardwareProfile>) -> String {
    let Some(hw) = hardware else {
        return "Probing memory budget…".to_owned();
    };
    let ram = format!(
        "{} RAM free",
        format_bytes_gib(hw.available_system_ram_bytes)
    );
    if hw.gpus.is_empty() {
        format!("CPU only · {ram}")
    } else {
        format!(
            "{} VRAM free · {ram}",
            format_bytes_gib(hw.free_vram_bytes())
        )
    }
}

fn capability_chip(
    cap: ModelCapability,
    active: Option<ModelCapability>,
) -> Element<'static, UiMessage> {
    let (label, kind) = capability_meta(cap);
    let is_active = active == Some(cap);
    let tint = if is_active {
        theme::ACCENT_HOVER
    } else {
        theme::TEXT_SECONDARY
    };
    button(
        row![icon(kind, 13.0, tint), text(label).size(12)]
            .spacing(6)
            .align_y(Center),
    )
    .width(Fill)
    .padding([6, 8])
    .style(theme::chip_button(is_active))
    .on_press(UiMessage::HubCapabilityToggled(cap))
    .into()
}
