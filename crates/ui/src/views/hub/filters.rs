use iced::widget::{button, column, pick_list, row, text, text_input};
use iced::{Center, Element, Fill, Length};
use yali_core::{HardwareProfile, ModelCapability};

use crate::icons::{Icon, icon};
use crate::message::{HubSortOption, UiMessage, format_bytes_gib};
use crate::state::AppState;
use crate::theme;
use crate::views::hub::{ALL_CAPABILITIES, capability_meta};
use crate::views::widgets::{Tone, single_line, split_row, text_button};

pub fn filter_card(state: &AppState) -> Element<'_, UiMessage> {
    let pal = theme::p();
    let search = row![
        icon(Icon::Search, theme::ICON_MD, pal.text_muted),
        text_input("Search Hugging Face GGUF models…", &state.hub.search_query)
            .on_input(UiMessage::HubSearchQueryChanged)
            .on_submit(UiMessage::HubSearchSubmit)
            .size(13)
            .padding([8, 10])
            .style(theme::studio_text_input),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Center);

    let sort = pick_list(
        HubSortOption::ALL,
        Some(HubSortOption(state.hub.sort_order)),
        UiMessage::HubSortChanged,
    )
    .width(Length::Fixed(170.0))
    .text_size(12.5)
    .padding([8, 10])
    .style(theme::studio_pick_list)
    .menu_style(theme::studio_menu);

    let mut chips = row![fit_chip(state.hub.fits_device_only)]
        .spacing(6)
        .align_y(Center);
    for cap in ALL_CAPABILITIES {
        chips = chips.push(capability_chip(cap, state.hub.capability_filter));
    }

    iced::widget::container(
        column![
            split_row(
                search,
                row![
                    sort,
                    text_button("Reset", Tone::Ghost, Some(UiMessage::HubClearFilters))
                ]
                .spacing(theme::SPACE_SM)
                .align_y(Center),
            ),
            split_row(
                chips.wrap(),
                single_line(budget_line(state.hardware.as_ref()))
                    .size(11.5)
                    .color(pal.text_muted),
            ),
        ]
        .spacing(theme::SPACE_MD),
    )
    .width(Fill)
    .padding(theme::SPACE_LG)
    .style(theme::card)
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

fn fit_chip<'a>(is_active: bool) -> Element<'a, UiMessage> {
    let tint = if is_active {
        theme::p().accent_hover
    } else {
        theme::p().text_secondary
    };
    button(
        row![
            icon(Icon::Cpu, 13.0, tint),
            text("Fits on this device").size(12)
        ]
        .spacing(6)
        .align_y(Center),
    )
    .padding([6, 12])
    .style(theme::chip_button(is_active))
    .on_press(UiMessage::HubFitsDeviceToggled(!is_active))
    .into()
}

fn capability_chip(
    cap: ModelCapability,
    active: Option<ModelCapability>,
) -> Element<'static, UiMessage> {
    let (label, kind) = capability_meta(cap);
    let is_active = active == Some(cap);
    let tint = if is_active {
        theme::p().accent_hover
    } else {
        theme::p().text_secondary
    };
    button(
        row![icon(kind, 13.0, tint), text(label).size(12)]
            .spacing(6)
            .align_y(Center),
    )
    .padding([6, 12])
    .style(theme::chip_button(is_active))
    .on_press(UiMessage::HubCapabilityToggled(cap))
    .into()
}
