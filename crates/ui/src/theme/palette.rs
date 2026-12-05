use std::sync::atomic::{AtomicBool, Ordering};

use iced::{Color, color};
use yali_core::ThemeMode;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub canvas: Color,
    pub surface: Color,
    pub recessed: Color,
    pub hover: Color,
    pub track: Color,
    pub track_border: Color,
    pub pill_active: Color,
    pub border: Color,
    pub border_strong: Color,
    pub text: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_pressed: Color,
    pub accent_soft: Color,
    pub on_accent: Color,
    pub shadow: Color,
}

pub const DARK: Palette = Palette {
    canvas: color!(0x121316),
    surface: color!(0x1A1C20),
    recessed: color!(0x111215),
    hover: color!(0x262930),
    track: color!(0x111215),
    track_border: color!(0x2A2E37),
    pill_active: color!(0x262930),
    border: color!(0x2A2E37),
    border_strong: color!(0x3A3F4B),
    text: color!(0xF3F4F6),
    text_secondary: color!(0x9CA3AF),
    text_muted: color!(0x6B7280),
    accent: color!(0xF59E0B),
    accent_hover: color!(0xFBBF24),
    accent_pressed: color!(0xD97706),
    accent_soft: color!(0xF59E0B, 0.14),
    on_accent: color!(0x111215),
    shadow: color!(0x000000, 0.45),
};

pub const LIGHT: Palette = Palette {
    canvas: color!(0xF6F7F9),
    surface: color!(0xFFFFFF),
    recessed: color!(0xF1F3F6),
    hover: color!(0xF1F3F6),
    track: color!(0xEEF0F4),
    track_border: color!(0xDDE1E7),
    pill_active: color!(0xFFFFFF),
    border: color!(0xE5E7EB),
    border_strong: color!(0xD1D5DB),
    text: color!(0x111827),
    text_secondary: color!(0x4B5563),
    text_muted: color!(0x6B7280),
    accent: color!(0xF59E0B),
    accent_hover: color!(0xD97706),
    accent_pressed: color!(0xB45309),
    accent_soft: color!(0xF59E0B, 0.14),
    on_accent: color!(0x111827),
    shadow: color!(0x111827, 0.10),
};

static LIGHT_ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn set_mode(mode: ThemeMode) {
    LIGHT_ACTIVE.store(mode == ThemeMode::Light, Ordering::Relaxed);
}

pub fn mode() -> ThemeMode {
    if LIGHT_ACTIVE.load(Ordering::Relaxed) {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    }
}

pub fn palette_for(mode: ThemeMode) -> &'static Palette {
    match mode {
        ThemeMode::Dark => &DARK,
        ThemeMode::Light => &LIGHT,
    }
}

pub fn p() -> &'static Palette {
    palette_for(mode())
}
