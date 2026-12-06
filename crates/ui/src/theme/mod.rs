mod buttons;
mod controls;
mod palette;

pub use buttons::*;
pub use controls::*;
pub use palette::{DARK, LIGHT, Palette, mode, p, palette_for, set_mode};

use iced::widget::{container, markdown, rule};
use iced::{Background, Color, Font, Padding, Shadow, Theme, Vector, border, color, font};
use yali_core::ThemeMode;

pub const SUCCESS: Color = color!(0x10B981);
pub const WARNING: Color = color!(0xF59E0B);
pub const DANGER: Color = color!(0xEF4444);

pub const SPACE_XS: f32 = 4.0;
pub const SPACE_SM: f32 = 8.0;
pub const SPACE_MD: f32 = 12.0;
pub const SPACE_LG: f32 = 16.0;
pub const SPACE_XL: f32 = 24.0;
pub const GRID_GAP: f32 = 20.0;

pub const RADIUS: f32 = 8.0;
pub const RADIUS_CARD: f32 = 12.0;
pub const RADIUS_PILL: f32 = 999.0;

pub const ICON_SM: f32 = 14.0;
pub const ICON_MD: f32 = 16.0;

pub const SEMIBOLD: Font = Font {
    weight: font::Weight::Semibold,
    ..Font::DEFAULT
};

pub const BOLD: Font = Font {
    weight: font::Weight::Bold,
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

pub fn app_theme(mode: ThemeMode) -> Theme {
    let pal = palette_for(mode);
    let name = match mode {
        ThemeMode::Dark => "Yali Dark",
        ThemeMode::Light => "Yali Light",
    };
    Theme::custom(
        name,
        iced::theme::Palette {
            background: pal.canvas,
            text: pal.text,
            primary: pal.accent,
            success: SUCCESS,
            warning: WARNING,
            danger: DANGER,
        },
    )
}

pub fn markdown_settings() -> markdown::Settings {
    let pal = p();
    let style = markdown::Style {
        font: Font::default(),
        inline_code_highlight: markdown::Highlight {
            background: pal.recessed.into(),
            border: border::rounded(4.0),
        },
        inline_code_padding: pad(1.0, 4.0, 1.0, 4.0),
        inline_code_color: pal.accent_pressed,
        inline_code_font: Font::MONOSPACE,
        code_block_font: Font::MONOSPACE,
        link_color: pal.accent_hover,
    };
    markdown::Settings::with_text_size(14.5, style)
}

pub fn hairline(_theme: &Theme) -> rule::Style {
    rule::Style {
        color: p().border,
        radius: border::Radius::default(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

fn fill(bg: Color) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg)),
        text_color: Some(p().text),
        ..container::Style::default()
    }
}

fn soft_shadow(blur: f32, dy: f32) -> Shadow {
    Shadow {
        color: p().shadow,
        offset: Vector::new(0.0, dy),
        blur_radius: blur,
    }
}

pub fn canvas(_theme: &Theme) -> container::Style {
    fill(p().canvas)
}

pub fn top_bar(_theme: &Theme) -> container::Style {
    fill(p().surface)
}

pub fn card(_theme: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(RADIUS_CARD).width(1.0).color(p().border),
        ..fill(p().surface)
    }
}

pub fn recessed_box(_theme: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(RADIUS).width(1.0).color(p().border),
        ..fill(p().recessed)
    }
}

pub fn nav_track(_theme: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(RADIUS_PILL)
            .width(1.0)
            .color(p().track_border),
        ..fill(p().track)
    }
}

pub fn elevated(_theme: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(RADIUS).width(1.0).color(p().border),
        ..fill(p().surface)
    }
}

pub fn composer_dock(_theme: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(RADIUS_CARD).width(1.0).color(p().border),
        shadow: soft_shadow(18.0, 6.0),
        ..fill(p().surface)
    }
}

pub fn popover(_theme: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(RADIUS_CARD)
            .width(1.0)
            .color(p().border_strong),
        shadow: soft_shadow(28.0, 10.0),
        ..fill(p().surface)
    }
}

pub fn tooltip_box(_theme: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(RADIUS).width(1.0).color(p().border_strong),
        text_color: Some(p().text_secondary),
        ..fill(p().surface)
    }
}

pub fn user_bubble(_theme: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(RADIUS_CARD).width(1.0).color(p().border),
        ..fill(p().surface)
    }
}

pub fn code_shell(_theme: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(RADIUS).width(1.0).color(p().border),
        ..fill(p().recessed)
    }
}

pub fn code_header(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(p().text_muted),
        ..container::Style::default()
    }
}

pub fn reasoning_panel(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(p().text_secondary),
        border: border::rounded(RADIUS),
        ..fill(p().recessed)
    }
}

pub fn toast_box(is_error: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        border: border::rounded(RADIUS_CARD).width(1.0).color(if is_error {
            DANGER
        } else {
            p().border_strong
        }),
        shadow: soft_shadow(20.0, 8.0),
        ..fill(p().surface)
    }
}

pub fn pill(tint: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(Color { a: 0.13, ..tint })),
        text_color: Some(tint),
        border: border::rounded(RADIUS_PILL),
        ..container::Style::default()
    }
}

pub fn neutral_pill(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(p().recessed)),
        text_color: Some(p().text_secondary),
        border: border::rounded(RADIUS_PILL).width(1.0).color(p().border),
        ..container::Style::default()
    }
}

pub fn accent_badge(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(p().accent)),
        text_color: Some(p().on_accent),
        border: border::rounded(RADIUS_PILL),
        shadow: soft_shadow(6.0, 2.0),
        ..container::Style::default()
    }
}

pub fn status_dot(tint: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(tint)),
        border: border::rounded(RADIUS_PILL),
        ..container::Style::default()
    }
}

pub fn active_row(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(p().accent_soft)),
        border: border::rounded(RADIUS),
        ..container::Style::default()
    }
}
