use iced::widget::{button, column, container, progress_bar, row, space, text, tooltip};
use iced::{Center, Color, Element, Fill, Font};
use yali_core::HardwareProfile;

use crate::icons::{Icon, icon};
use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{truncate, with_tooltip};

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

struct Meter {
    label: &'static str,
    used: u64,
    total: u64,
}

impl Meter {
    fn ratio(&self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        (self.used as f64 / self.total as f64).clamp(0.0, 1.0) as f32
    }

    fn tint(&self) -> Color {
        match self.ratio() {
            r if r < 0.75 => theme::SUCCESS,
            r if r < 0.9 => theme::WARNING,
            _ => theme::DANGER,
        }
    }

    fn summary(&self) -> String {
        format!(
            "{:.1} / {:.1} GiB",
            self.used as f64 / GIB,
            self.total as f64 / GIB
        )
    }
}

fn meters(hw: &HardwareProfile) -> Vec<Meter> {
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

fn device_title(hw: &HardwareProfile) -> String {
    hw.gpus.first().map_or_else(
        || format!("CPU only · {} cores", hw.cpu_cores),
        |gpu| gpu.name.clone(),
    )
}

fn meter_row(meter: &Meter) -> Element<'static, UiMessage> {
    column![
        row![
            text(meter.label)
                .size(10.5)
                .font(Font::MONOSPACE)
                .color(theme::TEXT_MUTED),
            space::horizontal(),
            text(meter.summary())
                .size(10.5)
                .font(Font::MONOSPACE)
                .color(theme::TEXT_SECONDARY),
        ]
        .align_y(Center),
        progress_bar(0.0..=1.0, meter.ratio())
            .length(Fill)
            .girth(3)
            .style(theme::studio_progress_bar(meter.tint())),
    ]
    .spacing(4)
    .into()
}

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let body: Element<'_, UiMessage> = match &state.hardware {
        None => row![
            icon(Icon::Cpu, theme::ICON_SM, theme::TEXT_MUTED),
            text("Probing hardware…")
                .size(11.5)
                .color(theme::TEXT_MUTED),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Center)
        .into(),
        Some(hw) => {
            let mut stack = column![
                row![
                    icon(Icon::Cpu, theme::ICON_SM, theme::TEXT_MUTED),
                    text(truncate(&device_title(hw), 28))
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                ]
                .spacing(theme::SPACE_SM)
                .align_y(Center)
            ]
            .spacing(theme::SPACE_SM);
            for meter in meters(hw) {
                stack = stack.push(meter_row(&meter));
            }
            stack.into()
        }
    };
    let btn = button(body)
        .width(Fill)
        .padding([8, 10])
        .style(theme::ghost_button)
        .on_press(UiMessage::ProbeHardware);
    container(with_tooltip(
        btn,
        "Re-probe hardware",
        tooltip::Position::Top,
    ))
    .padding([theme::SPACE_XS, 0.0])
    .into()
}

pub fn rail_indicator(state: &AppState) -> Element<'_, UiMessage> {
    let (tint, tip) = match &state.hardware {
        None => (theme::TEXT_MUTED, "Probing hardware…".to_owned()),
        Some(hw) => {
            let all = meters(hw);
            let worst = all
                .iter()
                .max_by(|a, b| a.ratio().total_cmp(&b.ratio()))
                .map_or(theme::TEXT_MUTED, Meter::tint);
            let lines: Vec<String> = all
                .iter()
                .map(|m| format!("{} {}", m.label, m.summary()))
                .collect();
            (worst, lines.join("  ·  "))
        }
    };
    let btn = button(container(icon(Icon::Cpu, theme::ICON_MD, tint)).center(36))
        .padding(0)
        .style(theme::ghost_button)
        .on_press(UiMessage::ProbeHardware);
    with_tooltip(btn, tip, tooltip::Position::Right)
}
