use iced::font::{self, Font};
use iced::widget::{button, checkbox, column, container, pick_list, row, rule, space, text};
use iced::{Center, Element, Fill};
use yali_core::{HardwareProfile, ModelCapability};

use crate::message::{HubSortOption, UiMessage, format_bytes_gib};
use crate::state::AppState;
use crate::theme;
use crate::views::hub::capability_meta;

const FILTER_PANE_WIDTH: f32 = 236.0;
const ALL_CAPABILITIES: [ModelCapability; 4] = [
    ModelCapability::Vision,
    ModelCapability::ToolUse,
    ModelCapability::Reasoning,
    ModelCapability::Coding,
];

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let bold_font = Font {
        weight: font::Weight::Semibold,
        ..Font::default()
    };

    let header = row![
        text("Filters")
            .size(14)
            .font(bold_font)
            .color(theme::TEXT_PRIMARY),
        space::horizontal(),
        button(text("Reset").size(11))
            .padding([3, 8])
            .style(theme::ghost_button)
            .on_press(UiMessage::HubClearFilters),
    ]
    .align_y(Center);

    let fit_section = render_hardware_fit_section(state);
    let capability_section = render_capability_chips(state);
    let sort_section = render_sort_section(state);

    container(
        column![
            header,
            rule::horizontal(1),
            fit_section,
            rule::horizontal(1),
            capability_section,
            rule::horizontal(1),
            sort_section,
            space::vertical(),
        ]
        .spacing(theme::SPACE_MD)
        .padding(theme::SPACE_MD)
        .width(Fill)
        .height(Fill),
    )
    .width(FILTER_PANE_WIDTH)
    .height(Fill)
    .style(theme::sidebar_shell)
    .into()
}

fn render_hardware_fit_section(state: &AppState) -> Element<'_, UiMessage> {
    let budget_text = format_hardware_budget(state.hardware.as_ref());
    let fit_check = checkbox(state.hub.fits_device_only)
        .label("Fits on this device")
        .size(15)
        .text_size(13)
        .on_toggle(UiMessage::HubFitsDeviceToggled);

    let hw_card = container(
        column![
            text("Detected Budget").size(11).color(theme::TEXT_MUTED),
            text(budget_text).size(11.5).color(theme::TEXT_SECONDARY),
        ]
        .spacing(3),
    )
    .width(Fill)
    .padding(theme::SPACE_SM)
    .style(theme::reasoning_panel);

    column![
        text("Hardware Fit").size(12).color(theme::TEXT_SECONDARY),
        fit_check,
        hw_card,
    ]
    .spacing(theme::SPACE_SM)
    .into()
}

fn format_hardware_budget(hardware: Option<&HardwareProfile>) -> String {
    let Some(hw) = hardware else {
        return "Probing system RAM & GPU VRAM…".to_owned();
    };
    let ram = format!(
        "RAM: {} free / {}",
        format_bytes_gib(hw.available_system_ram_bytes),
        format_bytes_gib(hw.total_system_ram_bytes)
    );
    if hw.gpus.is_empty() {
        format!("{ram}\nVRAM: CPU only ({} cores)", hw.cpu_cores)
    } else {
        format!(
            "{ram}\nVRAM: {} free / {}",
            format_bytes_gib(hw.free_vram_bytes()),
            format_bytes_gib(hw.total_vram_bytes())
        )
    }
}

fn render_capability_chips(state: &AppState) -> Element<'_, UiMessage> {
    let row_one = row![
        capability_chip(ALL_CAPABILITIES[0], state.hub.capability_filter),
        capability_chip(ALL_CAPABILITIES[1], state.hub.capability_filter),
    ]
    .spacing(theme::SPACE_SM);

    let row_two = row![
        capability_chip(ALL_CAPABILITIES[2], state.hub.capability_filter),
        capability_chip(ALL_CAPABILITIES[3], state.hub.capability_filter),
    ]
    .spacing(theme::SPACE_SM);

    column![
        text("Capabilities").size(12).color(theme::TEXT_SECONDARY),
        row_one,
        row_two,
    ]
    .spacing(theme::SPACE_SM)
    .into()
}

fn capability_chip(
    cap: ModelCapability,
    active: Option<ModelCapability>,
) -> Element<'static, UiMessage> {
    let (label, tint) = capability_meta(cap);
    let is_active = active == Some(cap);
    let content = row![
        text("●")
            .size(9)
            .color(if is_active { theme::BG_APP } else { tint }),
        text(label).size(12),
    ]
    .spacing(5)
    .align_y(Center);

    button(content)
        .width(Fill)
        .padding([6, 8])
        .style(if is_active {
            theme::primary_button
        } else {
            theme::subtle_button
        })
        .on_press(UiMessage::HubCapabilityToggled(cap))
        .into()
}

fn render_sort_section(state: &AppState) -> Element<'_, UiMessage> {
    let picker = pick_list(
        HubSortOption::ALL,
        Some(HubSortOption(state.hub.sort_order)),
        UiMessage::HubSortChanged,
    )
    .width(Fill)
    .text_size(12.5)
    .padding([7, 10])
    .style(theme::studio_pick_list);

    column![
        text("Sort Order").size(12).color(theme::TEXT_SECONDARY),
        picker,
    ]
    .spacing(theme::SPACE_SM)
    .into()
}
