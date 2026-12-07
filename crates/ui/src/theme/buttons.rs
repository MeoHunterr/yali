use iced::widget::button;
use iced::{Background, Color, Shadow, Theme, Vector, border};

use super::{DANGER, RADIUS, RADIUS_PILL, WARNING, p};

fn flat(bg: Color, fg: Color) -> button::Style {
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: fg,
        border: border::rounded(RADIUS),
        shadow: Shadow::default(),
        snap: true,
    }
}

fn outlined(bg: Color, fg: Color, edge: Color, radius: f32) -> button::Style {
    button::Style {
        border: border::rounded(radius).width(1.0).color(edge),
        ..flat(bg, fg)
    }
}

pub fn primary_button(_theme: &Theme, status: button::Status) -> button::Style {
    let pal = p();
    match status {
        button::Status::Active => flat(pal.accent, pal.on_accent),
        button::Status::Hovered => flat(pal.accent_hover, pal.on_accent),
        button::Status::Pressed => flat(pal.accent_pressed, pal.on_accent),
        button::Status::Disabled => flat(pal.hover, pal.text_muted),
    }
}

pub fn danger_button(_theme: &Theme, status: button::Status) -> button::Style {
    let pal = p();
    match status {
        button::Status::Active => flat(Color { a: 0.12, ..DANGER }, DANGER),
        button::Status::Hovered | button::Status::Pressed => flat(DANGER, Color::WHITE),
        button::Status::Disabled => flat(Color::TRANSPARENT, pal.text_muted),
    }
}

pub fn subtle_button(_theme: &Theme, status: button::Status) -> button::Style {
    let pal = p();
    match status {
        button::Status::Active => outlined(pal.surface, pal.text, pal.border, RADIUS),
        button::Status::Hovered => outlined(pal.hover, pal.text, pal.border_strong, RADIUS),
        button::Status::Pressed => outlined(pal.recessed, pal.text, pal.border_strong, RADIUS),
        button::Status::Disabled => outlined(pal.surface, pal.text_muted, pal.border, RADIUS),
    }
}

pub fn ghost_button(_theme: &Theme, status: button::Status) -> button::Style {
    let pal = p();
    match status {
        button::Status::Active => flat(Color::TRANSPARENT, pal.text_secondary),
        button::Status::Hovered => flat(pal.hover, pal.text),
        button::Status::Pressed => flat(pal.border, pal.text),
        button::Status::Disabled => flat(Color::TRANSPARENT, pal.text_muted),
    }
}

pub fn nav_pill(is_active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let pal = p();
        if is_active {
            return button::Style {
                shadow: Shadow {
                    color: pal.shadow,
                    offset: Vector::new(0.0, 1.0),
                    blur_radius: 4.0,
                },
                ..outlined(pal.pill_active, pal.text, pal.track_border, RADIUS_PILL)
            };
        }
        let fg = match status {
            button::Status::Hovered | button::Status::Pressed => pal.text,
            _ => pal.text_secondary,
        };
        outlined(Color::TRANSPARENT, fg, Color::TRANSPARENT, RADIUS_PILL)
    }
}

pub fn row_button(is_active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let pal = p();
        if is_active {
            return flat(pal.accent_soft, pal.accent_hover);
        }
        match status {
            button::Status::Hovered | button::Status::Pressed => flat(pal.hover, pal.text),
            _ => flat(Color::TRANSPARENT, pal.text_secondary),
        }
    }
}

pub fn list_item_button(is_selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let pal = p();
        match (is_selected, status) {
            (true, _) => outlined(
                pal.hover,
                pal.text,
                Color {
                    a: 0.45,
                    ..pal.accent
                },
                RADIUS,
            ),
            (false, button::Status::Hovered | button::Status::Pressed) => {
                outlined(pal.recessed, pal.text, Color::TRANSPARENT, RADIUS)
            }
            _ => outlined(Color::TRANSPARENT, pal.text, Color::TRANSPARENT, RADIUS),
        }
    }
}

pub fn chip_button(is_active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let pal = p();
        match (is_active, status) {
            (true, _) => outlined(
                pal.accent_soft,
                pal.accent_hover,
                Color {
                    a: 0.45,
                    ..pal.accent
                },
                RADIUS_PILL,
            ),
            (false, button::Status::Hovered | button::Status::Pressed) => {
                outlined(pal.hover, pal.text, pal.border_strong, RADIUS_PILL)
            }
            _ => outlined(pal.surface, pal.text_secondary, pal.border, RADIUS_PILL),
        }
    }
}

pub fn amber_chip_button(is_active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let pal = p();
        match (is_active, status) {
            (true, _) => outlined(
                Color { a: 0.16, ..WARNING },
                WARNING,
                Color { a: 0.50, ..WARNING },
                RADIUS_PILL,
            ),
            (false, button::Status::Hovered | button::Status::Pressed) => {
                outlined(pal.hover, pal.text, pal.border_strong, RADIUS_PILL)
            }
            _ => outlined(pal.surface, pal.text_muted, pal.border, RADIUS_PILL),
        }
    }
}

pub fn switcher_pill(is_open: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let pal = p();
        let bg = match (is_open, status) {
            (true, _) | (false, button::Status::Hovered | button::Status::Pressed) => pal.hover,
            _ => pal.surface,
        };
        let edge = if is_open {
            Color {
                a: 0.55,
                ..pal.accent
            }
        } else {
            pal.border
        };
        outlined(bg, pal.text, edge, RADIUS_PILL)
    }
}

pub fn send_button(theme: &Theme, status: button::Status) -> button::Style {
    let mut style = primary_button(theme, status);
    style.border = border::rounded(RADIUS);
    style
}

pub fn stop_button(_theme: &Theme, status: button::Status) -> button::Style {
    let pal = p();
    let bg = match status {
        button::Status::Hovered | button::Status::Pressed => pal.border_strong,
        _ => pal.hover,
    };
    flat(bg, pal.text)
}

pub fn amber_primary_button(_theme: &Theme, status: button::Status) -> button::Style {
    let pal = p();
    let fg = Color::from_rgb8(0x18, 0x12, 0x05);
    let hover = Color::from_rgb8(0xFB, 0xBF, 0x24);
    let pressed = Color::from_rgb8(0xD9, 0x77, 0x06);
    match status {
        button::Status::Active => flat(WARNING, fg),
        button::Status::Hovered => flat(hover, fg),
        button::Status::Pressed => flat(pressed, fg),
        button::Status::Disabled => flat(pal.hover, pal.text_muted),
    }
}

pub fn floating_scroll_pill(_theme: &Theme, status: button::Status) -> button::Style {
    let pal = p();
    let bg = match status {
        button::Status::Hovered | button::Status::Pressed => pal.hover,
        _ => pal.surface,
    };
    button::Style {
        shadow: Shadow {
            color: pal.shadow,
            offset: Vector::new(0.0, 2.0),
            blur_radius: 10.0,
        },
        ..outlined(bg, pal.text, pal.border_strong, RADIUS_PILL)
    }
}
