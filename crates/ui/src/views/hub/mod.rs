pub mod downloads;
pub mod filters;
pub mod inspector;
pub mod results;

use std::time::{SystemTime, UNIX_EPOCH};

use iced::widget::{button, column, container, row, rule, space, text};
use iced::{Center, Color, Element, Fill};
use yali_core::{FitVerdict, ModelCapability};

use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let panes = row![
        filters::view(state),
        rule::vertical(1),
        results::view(state),
        rule::vertical(1),
        inspector::view(state),
    ]
    .width(Fill)
    .height(Fill);

    if let Some(banner) = render_hub_banner(state) {
        column![banner, panes].width(Fill).height(Fill).into()
    } else {
        panes.into()
    }
}

fn render_hub_banner(state: &AppState) -> Option<Element<'_, UiMessage>> {
    let (msg, is_err) = if let Some(err) = &state.error_banner {
        (err.as_str(), true)
    } else if let Some(note) = &state.status_notice {
        (note.as_str(), false)
    } else {
        return None;
    };
    let fg = if is_err {
        theme::TEXT_PRIMARY
    } else {
        theme::SUCCESS
    };
    let bar = container(
        row![
            text(msg).size(12).color(fg),
            space::horizontal(),
            button(text("Dismiss").size(11))
                .padding([3, 8])
                .style(theme::ghost_button)
                .on_press(UiMessage::DismissBanner),
        ]
        .align_y(Center),
    )
    .width(Fill)
    .padding([8, 16]);

    Some(if is_err {
        bar.style(theme::error_banner_box).into()
    } else {
        bar.style(theme::surface_card).into()
    })
}

pub(crate) fn fit_verdict_style(verdict: FitVerdict) -> (&'static str, Color) {
    match verdict {
        FitVerdict::FitsInVram => ("Fits in VRAM", theme::SUCCESS),
        FitVerdict::PartialGpuOffload => ("Partial GPU Offload", theme::WARNING),
        FitVerdict::FitsInSystemRam => ("System RAM Only", theme::ACCENT),
        FitVerdict::LikelyTooLarge => ("Likely Too Large", theme::DANGER),
    }
}

pub(crate) fn capability_meta(cap: ModelCapability) -> (&'static str, Color) {
    match cap {
        ModelCapability::Vision => ("Vision", theme::ACCENT),
        ModelCapability::ToolUse => ("Tool Use", theme::SUCCESS),
        ModelCapability::Reasoning => ("Reasoning", theme::WARNING),
        ModelCapability::Coding => ("Coding", iced::color!(0xA78BFA)),
    }
}

pub(crate) fn format_compact_count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

pub(crate) fn format_size_gb(bytes: u64) -> String {
    const GB: f64 = 1_000_000_000.0;
    const MB: f64 = 1_000_000.0;
    if bytes >= 100_000_000 {
        format!("{:.2} GB", bytes as f64 / GB)
    } else {
        format!("{:.1} MB", bytes as f64 / MB)
    }
}

pub(crate) fn format_speed_mbps(speed_bps: u64) -> String {
    format!("{:.1} MB/s", speed_bps as f64 / 1_000_000.0)
}

pub(crate) fn format_eta(eta_secs: Option<u64>) -> String {
    let Some(secs) = eta_secs else {
        return "--".to_owned();
    };
    if secs >= 3600 {
        format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

pub(crate) fn format_relative_age(updated_at: Option<&str>) -> String {
    let Some(raw) = updated_at else {
        return "Recently".to_owned();
    };
    let Some(date_part) = raw.get(..10) else {
        return "Recently".to_owned();
    };
    let mut parts = date_part.split('-');
    let (Some(y), Some(m), Some(d)) = (
        parts.next().and_then(|s| s.parse::<i64>().ok()),
        parts.next().and_then(|s| s.parse::<u32>().ok()),
        parts.next().and_then(|s| s.parse::<u32>().ok()),
    ) else {
        return "Recently".to_owned();
    };
    let then_days = days_from_civil(y, m, d);
    let now_days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(then_days, |dur| {
            i64::try_from(dur.as_secs() / 86_400).unwrap_or(then_days)
        });
    let diff = now_days.saturating_sub(then_days).max(0);
    if diff == 0 {
        "Today".to_owned()
    } else if diff < 14 {
        format!("{diff}d ago")
    } else if diff < 60 {
        format!("{}w ago", diff / 7)
    } else if diff < 365 {
        format!("{}mo ago", diff / 30)
    } else {
        format!("{}y ago", diff / 365)
    }
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    // Howard Hinnant's proleptic Gregorian civil-to-epoch-days algorithm.
    let y = year - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(month);
    let d = i64::from(day);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
