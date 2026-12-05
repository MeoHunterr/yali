mod controls;

pub use controls::*;

use iced::theme::Palette;
use iced::widget::{container, markdown, rule};
use iced::{Background, Color, Font, Padding, Shadow, Theme, Vector, border, color, font};

pub const BG_SHELL: Color = color!(0x111113);
pub const BG_CANVAS: Color = color!(0x161619);
pub const BG_ELEVATED: Color = color!(0x1E1E22);
pub const BG_HOVER: Color = color!(0x26262B);
pub const BG_CODE: Color = color!(0x111113);

pub const HAIRLINE: Color = color!(0x27272C);
pub const HAIRLINE_STRONG: Color = color!(0x3A3A41);

pub const TEXT_PRIMARY: Color = color!(0xF4F4F6);
pub const TEXT_SECONDARY: Color = color!(0xA1A1AA);
pub const TEXT_MUTED: Color = color!(0x71717A);

pub const ACCENT: Color = color!(0xF59E0B);
pub const ACCENT_HOVER: Color = color!(0xFBBF24);
pub const ACCENT_PRESSED: Color = color!(0xD97706);
pub const ACCENT_SOFT: Color = color!(0xF59E0B, 0.13);
pub const ON_ACCENT: Color = color!(0x111113);

pub const SUCCESS: Color = color!(0x10B981);
pub const WARNING: Color = color!(0xF59E0B);
pub const DANGER: Color = color!(0xEF4444);

pub const SPACE_XS: f32 = 4.0;
pub const SPACE_SM: f32 = 8.0;
pub const SPACE_MD: f32 = 12.0;
pub const SPACE_LG: f32 = 16.0;
pub const SPACE_XL: f32 = 24.0;

pub const RADIUS: f32 = 6.0;
pub const RADIUS_DOCK: f32 = 10.0;

pub const ICON_SM: f32 = 14.0;
pub const ICON_MD: f32 = 16.0;

pub const SEMIBOLD: Font = Font {
    weight: font::Weight::Semibold,
    ..Font::DEFAULT
};

pub const fn pad(top: f32, right: f32, bottom: f32, left: f32) -> Padding {
    Padding {
        top,
        right,
        bottom,
        left,
    }
}

pub fn studio_theme() -> Theme {
    Theme::custom(
        "Yali Carbon Obsidian",
        Palette {
            background: BG_CANVAS,
            text: TEXT_PRIMARY,
            primary: ACCENT,
            success: SUCCESS,
            warning: WARNING,
            danger: DANGER,
        },
    )
}

pub fn markdown_settings() -> markdown::Settings {
    let style = markdown::Style {
        font: Font::default(),
        inline_code_highlight: markdown::Highlight {
            background: BG_ELEVATED.into(),
            border: border::rounded(4.0),
        },
        inline_code_padding: Padding {
            top: 1.0,
            right: 4.0,
            bottom: 1.0,
            left: 4.0,
        },
        inline_code_color: ACCENT_HOVER,
        inline_code_font: Font::MONOSPACE,
        code_block_font: Font::MONOSPACE,
        link_color: ACCENT_HOVER,
    };
    markdown::Settings::with_text_size(14.5, style)
}

pub fn hairline(_theme: &Theme) -> rule::Style {
    rule::Style {
        color: HAIRLINE,
        radius: border::Radius::default(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

fn fill(bg: Color) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg)),
        text_color: Some(TEXT_PRIMARY),
        ..container::Style::default()
    }
}

pub fn shell(_theme: &Theme) -> container::Style {
    fill(BG_SHELL)
}

pub fn canvas(_theme: &Theme) -> container::Style {
    fill(BG_CANVAS)
}

pub fn elevated(_theme: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(RADIUS),
        ..fill(BG_ELEVATED)
    }
}

pub fn composer_dock(_theme: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(RADIUS_DOCK).width(1.0).color(HAIRLINE),
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.35),
            offset: Vector::new(0.0, 6.0),
            blur_radius: 18.0,
        },
        ..fill(BG_ELEVATED)
    }
}

pub fn popover(_theme: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(RADIUS_DOCK)
            .width(1.0)
            .color(HAIRLINE_STRONG),
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.55),
            offset: Vector::new(0.0, 10.0),
            blur_radius: 28.0,
        },
        ..fill(BG_ELEVATED)
    }
}

pub fn tooltip_box(_theme: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(RADIUS).width(1.0).color(HAIRLINE_STRONG),
        text_color: Some(TEXT_SECONDARY),
        ..fill(BG_HOVER)
    }
}

pub fn user_bubble(_theme: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(RADIUS_DOCK),
        ..fill(BG_ELEVATED)
    }
}

pub fn code_shell(_theme: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(RADIUS).width(1.0).color(HAIRLINE),
        ..fill(BG_CODE)
    }
}

pub fn code_header(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(TEXT_MUTED),
        ..container::Style::default()
    }
}

pub fn reasoning_panel(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(TEXT_SECONDARY),
        border: border::rounded(RADIUS),
        ..fill(BG_SHELL)
    }
}

pub fn toast_box(is_error: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        border: border::rounded(RADIUS).width(1.0).color(if is_error {
            DANGER
        } else {
            HAIRLINE_STRONG
        }),
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.5),
            offset: Vector::new(0.0, 6.0),
            blur_radius: 16.0,
        },
        ..fill(BG_ELEVATED)
    }
}

pub fn pill(tint: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(Color { a: 0.12, ..tint })),
        text_color: Some(tint),
        border: border::rounded(RADIUS),
        ..container::Style::default()
    }
}

pub fn neutral_pill(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_HOVER)),
        text_color: Some(TEXT_SECONDARY),
        border: border::rounded(RADIUS),
        ..container::Style::default()
    }
}

pub fn status_dot(tint: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(tint)),
        border: border::rounded(999.0),
        ..container::Style::default()
    }
}

pub fn active_row(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(ACCENT_SOFT)),
        border: border::rounded(RADIUS),
        ..container::Style::default()
    }
}
