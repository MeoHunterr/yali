use iced::widget::{
    button, checkbox, container, pick_list, progress_bar, scrollable, slider, text_editor,
    text_input,
};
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

pub fn studio_text_input(_theme: &Theme, status: text_input::Status) -> text_input::Style {
    let pal = p();
    let border_color = match status {
        text_input::Status::Focused { .. } => Color {
            a: 0.7,
            ..pal.accent
        },
        text_input::Status::Hovered => pal.border_strong,
        _ => pal.border,
    };
    text_input::Style {
        background: Background::Color(pal.recessed),
        border: border::rounded(RADIUS).width(1.0).color(border_color),
        icon: pal.text_muted,
        placeholder: pal.text_muted,
        value: pal.text,
        selection: Color {
            a: 0.3,
            ..pal.accent
        },
    }
}

pub fn composer_editor(_theme: &Theme, _status: text_editor::Status) -> text_editor::Style {
    let pal = p();
    text_editor::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: border::rounded(0.0),
        placeholder: pal.text_muted,
        value: pal.text,
        selection: Color {
            a: 0.3,
            ..pal.accent
        },
    }
}

pub fn studio_pick_list(_theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let pal = p();
    let border_color = match status {
        pick_list::Status::Opened { .. } => Color {
            a: 0.7,
            ..pal.accent
        },
        pick_list::Status::Hovered => pal.border_strong,
        pick_list::Status::Active => pal.border,
    };
    pick_list::Style {
        text_color: pal.text,
        placeholder_color: pal.text_muted,
        handle_color: pal.text_muted,
        background: Background::Color(pal.recessed),
        border: border::rounded(RADIUS).width(1.0).color(border_color),
    }
}

pub fn studio_checkbox(_theme: &Theme, status: checkbox::Status) -> checkbox::Style {
    let pal = p();
    let checked = match status {
        checkbox::Status::Active { is_checked }
        | checkbox::Status::Hovered { is_checked }
        | checkbox::Status::Disabled { is_checked } => is_checked,
    };
    let bg = if checked { pal.accent } else { pal.recessed };
    let edge = if checked {
        pal.accent
    } else {
        pal.border_strong
    };
    checkbox::Style {
        background: Background::Color(bg),
        icon_color: pal.on_accent,
        border: border::rounded(4.0).width(1.0).color(edge),
        text_color: Some(pal.text),
    }
}

pub fn studio_slider(_theme: &Theme, status: slider::Status) -> slider::Style {
    let pal = p();
    let handle_color = match status {
        slider::Status::Hovered | slider::Status::Dragged => pal.accent_hover,
        slider::Status::Active => pal.accent,
    };
    slider::Style {
        rail: slider::Rail {
            backgrounds: (Background::Color(pal.accent), Background::Color(pal.hover)),
            width: 3.0,
            border: border::rounded(2.0),
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle { radius: 6.0 },
            background: Background::Color(handle_color),
            border_width: 2.0,
            border_color: pal.surface,
        },
    }
}

pub fn studio_scrollable(_theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let pal = p();
    let scroller_color = match status {
        scrollable::Status::Hovered { .. } | scrollable::Status::Dragged { .. } => {
            pal.border_strong
        }
        scrollable::Status::Active { .. } => pal.border,
    };
    let rail = scrollable::Rail {
        background: None,
        border: border::rounded(0.0),
        scroller: scrollable::Scroller {
            background: Background::Color(scroller_color),
            border: border::rounded(4.0),
        },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: scrollable::AutoScroll {
            background: Background::Color(pal.surface),
            border: border::rounded(RADIUS),
            shadow: Shadow::default(),
            icon: pal.text,
        },
    }
}

pub fn studio_progress_bar(tint: Color) -> impl Fn(&Theme) -> progress_bar::Style {
    move |_theme: &Theme| progress_bar::Style {
        background: Background::Color(p().hover),
        bar: Background::Color(tint),
        border: border::rounded(RADIUS_PILL),
    }
}
