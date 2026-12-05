use iced::theme::Palette;
use iced::widget::{
    button, container, markdown, pick_list, progress_bar, scrollable, slider, text_editor,
    text_input,
};
use iced::{Background, Color, Font, Padding, Shadow, Theme, border, color};

pub const BG_APP: Color = color!(0x0B0D12);
pub const BG_SIDEBAR: Color = color!(0x10131B);
pub const BG_SURFACE: Color = color!(0x161B26);
pub const BG_ELEVATED: Color = color!(0x1E2534);
pub const BG_CODE: Color = color!(0x0D1017);

pub const BORDER_SUBTLE: Color = color!(0x242C3D);
pub const BORDER_STRONG: Color = color!(0x38455E);

pub const TEXT_PRIMARY: Color = color!(0xEEF2F8);
pub const TEXT_SECONDARY: Color = color!(0x9AA6BE);
pub const TEXT_MUTED: Color = color!(0x64718B);

pub const ACCENT: Color = color!(0x38BDF8);
pub const ACCENT_DIM: Color = color!(0x142F45);
pub const SUCCESS: Color = color!(0x34D399);
pub const WARNING: Color = color!(0xFBBF24);
pub const DANGER: Color = color!(0xF87171);
pub const DANGER_DIM: Color = color!(0x3B1820);

pub const SPACE_XS: f32 = 4.0;
pub const SPACE_SM: f32 = 8.0;
pub const SPACE_MD: f32 = 12.0;
pub const SPACE_LG: f32 = 16.0;

pub const RADIUS_SM: f32 = 6.0;
pub const RADIUS_MD: f32 = 8.0;
pub const RADIUS_LG: f32 = 10.0;

pub fn studio_theme() -> Theme {
    Theme::custom(
        "Yali Studio",
        Palette {
            background: BG_APP,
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
            border: border::rounded(4.0).width(1.0).color(BORDER_SUBTLE),
        },
        inline_code_padding: Padding {
            top: 1.0,
            right: 4.0,
            bottom: 1.0,
            left: 4.0,
        },
        inline_code_color: ACCENT,
        inline_code_font: Font::MONOSPACE,
        code_block_font: Font::MONOSPACE,
        link_color: ACCENT,
    };
    markdown::Settings::with_text_size(15.0, style)
}

pub fn app_shell(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_APP)),
        text_color: Some(TEXT_PRIMARY),
        ..container::Style::default()
    }
}

pub fn sidebar_shell(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SIDEBAR)),
        border: border::width(1.0).color(BORDER_SUBTLE),
        ..container::Style::default()
    }
}

pub fn header_bar(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_APP)),
        border: border::width(1.0).color(BORDER_SUBTLE),
        ..container::Style::default()
    }
}

pub fn surface_card(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SURFACE)),
        border: border::rounded(RADIUS_MD).width(1.0).color(BORDER_SUBTLE),
        ..container::Style::default()
    }
}

pub fn user_bubble(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(ACCENT_DIM)),
        text_color: Some(TEXT_PRIMARY),
        border: border::rounded(RADIUS_LG)
            .width(1.0)
            .color(Color { a: 0.35, ..ACCENT }),
        ..container::Style::default()
    }
}

pub fn assistant_card(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SURFACE)),
        text_color: Some(TEXT_PRIMARY),
        border: border::rounded(RADIUS_LG).width(1.0).color(BORDER_SUBTLE),
        ..container::Style::default()
    }
}

pub fn reasoning_panel(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_CODE)),
        text_color: Some(TEXT_SECONDARY),
        border: border::rounded(RADIUS_SM).width(1.0).color(BORDER_SUBTLE),
        ..container::Style::default()
    }
}

pub fn code_shell(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_CODE)),
        border: border::rounded(RADIUS_MD).width(1.0).color(BORDER_SUBTLE),
        ..container::Style::default()
    }
}

pub fn code_header(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_ELEVATED)),
        border: border::rounded(RADIUS_SM).width(1.0).color(BORDER_SUBTLE),
        ..container::Style::default()
    }
}

pub fn composer_box(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SURFACE)),
        border: border::rounded(RADIUS_LG).width(1.0).color(BORDER_STRONG),
        ..container::Style::default()
    }
}

pub fn toast_box(is_error: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| {
        let (bg, border_color) = if is_error {
            (DANGER_DIM, DANGER)
        } else {
            (BG_ELEVATED, SUCCESS)
        };
        container::Style {
            background: Some(Background::Color(bg)),
            text_color: Some(TEXT_PRIMARY),
            border: border::rounded(RADIUS_MD).width(1.0).color(border_color),
            shadow: Shadow {
                color: Color { a: 0.45, ..BG_APP },
                offset: iced::Vector::new(0.0, 4.0),
                blur_radius: 12.0,
            },
            ..container::Style::default()
        }
    }
}

pub fn pill_badge(tint: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(Color { a: 0.14, ..tint })),
        text_color: Some(tint),
        border: border::rounded(999.0)
            .width(1.0)
            .color(Color { a: 0.40, ..tint }),
        ..container::Style::default()
    }
}

pub fn primary_button(_theme: &Theme, status: button::Status) -> button::Style {
    let (bg, fg) = match status {
        button::Status::Active => (ACCENT, BG_APP),
        button::Status::Hovered => (color!(0x59CAFB), BG_APP),
        button::Status::Pressed => (color!(0x22A6E6), BG_APP),
        button::Status::Disabled => (BG_ELEVATED, TEXT_MUTED),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: fg,
        border: border::rounded(RADIUS_SM).width(1.0).color(bg),
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn danger_button(_theme: &Theme, status: button::Status) -> button::Style {
    let (bg, fg, border_color) = match status {
        button::Status::Active => (DANGER_DIM, DANGER, DANGER),
        button::Status::Hovered | button::Status::Pressed => (DANGER, BG_APP, DANGER),
        button::Status::Disabled => (BG_ELEVATED, TEXT_MUTED, BORDER_SUBTLE),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: fg,
        border: border::rounded(RADIUS_SM).width(1.0).color(border_color),
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn subtle_button(_theme: &Theme, status: button::Status) -> button::Style {
    let (bg, fg, border_color) = match status {
        button::Status::Active => (BG_ELEVATED, TEXT_PRIMARY, BORDER_SUBTLE),
        button::Status::Hovered => (BORDER_SUBTLE, TEXT_PRIMARY, BORDER_STRONG),
        button::Status::Pressed => (BG_SURFACE, TEXT_PRIMARY, ACCENT),
        button::Status::Disabled => (BG_SURFACE, TEXT_MUTED, BORDER_SUBTLE),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: fg,
        border: border::rounded(RADIUS_SM).width(1.0).color(border_color),
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn ghost_button(_theme: &Theme, status: button::Status) -> button::Style {
    let (bg, fg) = match status {
        button::Status::Active => (Color::TRANSPARENT, TEXT_SECONDARY),
        button::Status::Hovered => (BG_ELEVATED, TEXT_PRIMARY),
        button::Status::Pressed => (BORDER_SUBTLE, TEXT_PRIMARY),
        button::Status::Disabled => (Color::TRANSPARENT, TEXT_MUTED),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: fg,
        border: border::rounded(RADIUS_SM),
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn conversation_row_button(
    is_selected: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let (bg, fg, border_color) = if is_selected {
            (ACCENT_DIM, TEXT_PRIMARY, Color { a: 0.45, ..ACCENT })
        } else {
            match status {
                button::Status::Hovered | button::Status::Pressed => {
                    (BG_ELEVATED, TEXT_PRIMARY, BORDER_SUBTLE)
                }
                _ => (Color::TRANSPARENT, TEXT_SECONDARY, Color::TRANSPARENT),
            }
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: fg,
            border: border::rounded(RADIUS_SM).width(1.0).color(border_color),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn studio_text_input(_theme: &Theme, status: text_input::Status) -> text_input::Style {
    let border_color = match status {
        text_input::Status::Focused { .. } => ACCENT,
        text_input::Status::Hovered => BORDER_STRONG,
        _ => BORDER_SUBTLE,
    };
    text_input::Style {
        background: Background::Color(BG_CODE),
        border: border::rounded(RADIUS_SM).width(1.0).color(border_color),
        icon: TEXT_MUTED,
        placeholder: TEXT_MUTED,
        value: TEXT_PRIMARY,
        selection: ACCENT_DIM,
    }
}

pub fn studio_text_editor(_theme: &Theme, status: text_editor::Status) -> text_editor::Style {
    let border_color = match status {
        text_editor::Status::Focused { .. } => ACCENT,
        text_editor::Status::Hovered => BORDER_STRONG,
        _ => Color::TRANSPARENT,
    };
    text_editor::Style {
        background: Background::Color(BG_CODE),
        border: border::rounded(RADIUS_SM).width(1.0).color(border_color),
        placeholder: TEXT_MUTED,
        value: TEXT_PRIMARY,
        selection: ACCENT_DIM,
    }
}

pub fn studio_pick_list(_theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let border_color = match status {
        pick_list::Status::Opened { .. } => ACCENT,
        pick_list::Status::Hovered => BORDER_STRONG,
        pick_list::Status::Active => BORDER_SUBTLE,
    };
    pick_list::Style {
        text_color: TEXT_PRIMARY,
        placeholder_color: TEXT_MUTED,
        handle_color: TEXT_SECONDARY,
        background: Background::Color(BG_ELEVATED),
        border: border::rounded(RADIUS_SM).width(1.0).color(border_color),
    }
}

pub fn studio_slider(_theme: &Theme, status: slider::Status) -> slider::Style {
    let handle_color = match status {
        slider::Status::Hovered | slider::Status::Dragged => TEXT_PRIMARY,
        slider::Status::Active => ACCENT,
    };
    slider::Style {
        rail: slider::Rail {
            backgrounds: (Background::Color(ACCENT), Background::Color(BG_ELEVATED)),
            width: 4.0,
            border: border::rounded(2.0),
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle { radius: 7.0 },
            background: Background::Color(handle_color),
            border_width: 1.0,
            border_color: BG_APP,
        },
    }
}

pub fn studio_scrollable(_theme: &Theme, _status: scrollable::Status) -> scrollable::Style {
    let rail = scrollable::Rail {
        background: None,
        border: border::rounded(0.0),
        scroller: scrollable::Scroller {
            background: Background::Color(BORDER_STRONG),
            border: border::rounded(4.0),
        },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: scrollable::AutoScroll {
            background: Background::Color(BG_ELEVATED),
            border: border::rounded(0.0),
            shadow: Shadow::default(),
            icon: TEXT_PRIMARY,
        },
    }
}

pub fn studio_progress_bar(tint: Color) -> impl Fn(&Theme) -> progress_bar::Style {
    move |_theme: &Theme| progress_bar::Style {
        background: Background::Color(BG_ELEVATED),
        bar: Background::Color(tint),
        border: border::rounded(4.0),
    }
}
