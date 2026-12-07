use iced::widget::{button, container, markdown, rule};
use iced::{Background, Color, Font, Shadow, Theme, Vector, border, color};
use yali_core::ThemeMode;

use super::{RADIUS, mode, p, pad};

const CODE_BG: Color = color!(0x0E1117);
const CODE_HEADER_BG: Color = color!(0x161B22);
const CODE_BORDER: Color = color!(0x2A2F3A);
const CODE_TEXT: Color = color!(0xE6EDF3);
const CODE_HEADER_TEXT: Color = color!(0x9BA3B0);
const CODE_BTN_HOVER: Color = color!(0x252B36);

pub fn markdown_settings() -> markdown::Settings {
    markdown_settings_scaled(14.5)
}

pub fn markdown_settings_scaled(base_px: f32) -> markdown::Settings {
    let base = base_px.clamp(12.0, 20.0);
    let pal = p();
    let is_light = mode() == ThemeMode::Light;
    let inline_bg = if is_light {
        color!(0xECEFF4)
    } else {
        color!(0x22262F)
    };
    let inline_fg = if is_light {
        pal.accent_pressed
    } else {
        pal.accent_hover
    };
    let style = markdown::Style {
        font: Font::default(),
        inline_code_highlight: markdown::Highlight {
            background: inline_bg.into(),
            border: border::rounded(4.0).width(1.0).color(pal.border),
        },
        inline_code_padding: pad(1.5, 5.0, 1.5, 5.0),
        inline_code_color: inline_fg,
        inline_code_font: Font::MONOSPACE,
        code_block_font: Font::MONOSPACE,
        link_color: pal.accent_hover,
    };
    markdown::Settings {
        text_size: base.into(),
        h1_size: (base + 6.5).into(),
        h2_size: (base + 3.5).into(),
        h3_size: (base + 1.5).into(),
        h4_size: (base + 0.5).into(),
        h5_size: base.into(),
        h6_size: (base - 0.5).into(),
        code_size: (base - 1.5).max(11.0).into(),
        spacing: (base - 1.5).max(10.0).into(),
        style,
    }
}

pub fn code_shell(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(CODE_BG)),
        text_color: Some(CODE_TEXT),
        border: border::rounded(RADIUS).width(1.0).color(CODE_BORDER),
        shadow: Shadow {
            color: Color {
                a: if mode() == ThemeMode::Light {
                    0.12
                } else {
                    0.35
                },
                ..Color::BLACK
            },
            offset: Vector::new(0.0, 2.0),
            blur_radius: 8.0,
        },
        ..container::Style::default()
    }
}

pub fn code_header(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(CODE_HEADER_BG)),
        text_color: Some(CODE_HEADER_TEXT),
        border: border::Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: border::Radius {
                top_left: RADIUS,
                top_right: RADIUS,
                bottom_right: 0.0,
                bottom_left: 0.0,
            },
        },
        ..container::Style::default()
    }
}

pub fn code_divider(_theme: &Theme) -> rule::Style {
    rule::Style {
        color: CODE_BORDER,
        radius: border::Radius::default(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

pub fn code_copy_button(_theme: &Theme, status: button::Status) -> button::Style {
    let bg = match status {
        button::Status::Hovered | button::Status::Pressed => CODE_BTN_HOVER,
        _ => Color::TRANSPARENT,
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: CODE_TEXT,
        border: border::rounded(5.0),
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn blockquote_shell(_theme: &Theme) -> container::Style {
    let pal = p();
    container::Style {
        background: Some(Background::Color(pal.recessed)),
        text_color: Some(pal.text_secondary),
        border: border::rounded(6.0),
        ..container::Style::default()
    }
}

pub fn blockquote_bar(_theme: &Theme) -> rule::Style {
    rule::Style {
        color: p().accent,
        radius: border::rounded(2.0).radius,
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

pub fn table_shell(_theme: &Theme) -> container::Style {
    let pal = p();
    container::Style {
        background: Some(Background::Color(pal.surface)),
        text_color: Some(pal.text),
        border: border::rounded(RADIUS).width(1.0).color(pal.border),
        ..container::Style::default()
    }
}
