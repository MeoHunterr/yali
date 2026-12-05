use iced::widget::{column, progress_bar, row, text};
use iced::{Center, Color, Element, Fill, Font};
use yali_core::HardwareProfile;

use crate::icons::{Icon, icon};
use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{card, icon_button, single_line, split_row, wrapped};

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

pub struct Meter {
    pub label: &'static str,
    pub used: u64,
    pub total: u64,
}

impl Meter {
    pub fn ratio(&self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        (self.used as f64 / self.total as f64).clamp(0.0, 1.0) as f32
    }

    fn tint(&self) -> Color {
        if self.ratio() < 0.9 {
            theme::SUCCESS
        } else {
            theme::WARNING
        }
    }

    pub fn summary(&self) -> String {
        format!(
            "{:.1} / {:.1} GiB",
            self.used as f64 / GIB,
            self.total as f64 / GIB
        )
    }
}

pub fn meters(hw: &HardwareProfile) -> Vec<Meter> {
    let mut out = Vec::with_capacity(2);
    if !hw.gpus.is_empty() {
        let total = hw.total_vram_bytes();
        out.push(Meter {
            label: "VRAM",
            used: total.saturating_sub(hw.free_vram_bytes()),
            total,
        });
    }
    out.push(Meter {
        label: "RAM",
        used: hw
            .total_system_ram_bytes
            .saturating_sub(hw.available_system_ram_bytes),
        total: hw.total_system_ram_bytes,
    });
    out
}

pub fn device_title(hw: &HardwareProfile) -> String {
    hw.gpus.first().map_or_else(
        || format!("CPU only · {} cores", hw.cpu_cores),
        |gpu| gpu.name.clone(),
    )
}

fn meter_row(meter: &Meter) -> Element<'static, UiMessage> {
    let pal = theme::p();
    column![
        split_row(
            single_line(meter.label)
                .size(12)
                .font(theme::SEMIBOLD)
                .color(pal.text_secondary),
            single_line(meter.summary())
                .size(12)
                .font(Font::MONOSPACE)
                .color(pal.text),
        ),
        progress_bar(0.0..=1.0, meter.ratio())
            .length(Fill)
            .girth(6)
            .style(theme::studio_progress_bar(meter.tint())),
    ]
    .spacing(6)
    .into()
}

pub fn system_resources_card(state: &AppState) -> Element<'_, UiMessage> {
    let pal = theme::p();
    let body: Element<'_, UiMessage> = match &state.hardware {
        None => row![
            icon(Icon::Cpu, theme::ICON_SM, pal.text_muted),
            text("Probing hardware…").size(12.5).color(pal.text_muted),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center)
        .into(),
        Some(hw) => {
            let mut stack = column![
                row![
                    icon(Icon::Cpu, theme::ICON_MD, pal.accent),
                    wrapped(device_title(hw))
                        .size(13)
                        .font(theme::SEMIBOLD)
                        .color(pal.text),
                ]
                .spacing(theme::SPACE_SM)
                .align_y(Center)
            ]
            .spacing(theme::SPACE_MD);
            for meter in meters(hw) {
                stack = stack.push(meter_row(&meter));
            }
            stack
                .push(
                    text!("{} CPU cores", hw.cpu_cores)
                        .size(11.5)
                        .color(pal.text_muted),
                )
                .into()
        }
    };
    card(
        "System Resources",
        Some(icon_button(
            Icon::Refresh,
            "Re-probe hardware",
            Some(UiMessage::ProbeHardware),
        )),
        body,
    )
}
