pub mod downloads;
mod filters;
pub mod inspector;
pub mod results;

use std::time::{SystemTime, UNIX_EPOCH};

use iced::widget::{column, row};
use iced::{Color, Element, Fill};
use yali_core::{FitVerdict, ModelCapability};

use crate::icons::Icon;
use crate::message::UiMessage;
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{count_pill, page_header, single_line, two_column};

pub const ALL_CAPABILITIES: [ModelCapability; 4] = [
    ModelCapability::Vision,
    ModelCapability::ToolUse,
    ModelCapability::Reasoning,
    ModelCapability::Coding,
];

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let source = if state.hub.search_loading {
        "Updating…"
    } else {
        "huggingface.co"
    };
    let header = page_header(
        "Model Search",
        Some(count_pill("GGUF")),
        single_line(source).size(12).color(theme::p().text_muted),
    );
    let split = row![two_column(
        results::view(state),
        inspector::view(state),
        (5, 7)
    )]
    .height(Fill);
    column![header, filters::filter_card(state), split]
        .spacing(theme::GRID_GAP)
        .padding([theme::SPACE_XL, theme::SPACE_XL])
        .width(Fill)
        .height(Fill)
        .into()
}

pub(crate) struct FitStyle {
    pub label: &'static str,
    pub tint: Color,
    pub bar_level: f32,
}

pub(crate) fn fit_verdict_style(verdict: FitVerdict) -> FitStyle {
    let (label, tint, bar_level) = match verdict {
        FitVerdict::FitsInVram => ("Fits in VRAM", theme::SUCCESS, 1.0),
        FitVerdict::PartialGpuOffload => ("Partial offload", theme::WARNING, 0.66),
        FitVerdict::FitsInSystemRam => ("System RAM only", theme::p().text_secondary, 0.4),
        FitVerdict::LikelyTooLarge => ("Too large", theme::DANGER, 0.15),
    };
    FitStyle {
        label,
        tint,
        bar_level,
    }
}

pub(crate) fn capability_meta(cap: ModelCapability) -> (&'static str, Icon) {
    match cap {
        ModelCapability::Vision => ("Vision", Icon::Eye),
        ModelCapability::ToolUse => ("Tool Use", Icon::Wrench),
        ModelCapability::Reasoning => ("Reasoning", Icon::Sparkles),
        ModelCapability::Coding => ("Coding", Icon::Code),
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
