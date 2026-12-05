use iced::widget::{
    button, container, pick_list, progress_bar, scrollable, slider, text_editor, text_input,
};
use iced::{Background, Color, Shadow, Theme, border};

use super::{
    ACCENT, ACCENT_HOVER, ACCENT_PRESSED, ACCENT_SOFT, BG_CODE, BG_ELEVATED, BG_HOVER, DANGER,
    HAIRLINE, HAIRLINE_STRONG, ON_ACCENT, RADIUS, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};

fn flat(bg: Color, fg: Color) -> button::Style {
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: fg,
        border: border::rounded(RADIUS),
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn primary_button(_theme: &Theme, status: button::Status) -> button::Style {
    match status {
        button::Status::Active => flat(ACCENT, ON_ACCENT),
        button::Status::Hovered => flat(ACCENT_HOVER, ON_ACCENT),
        button::Status::Pressed => flat(ACCENT_PRESSED, ON_ACCENT),
        button::Status::Disabled => flat(BG_HOVER, TEXT_MUTED),
    }
}

pub fn danger_button(_theme: &Theme, status: button::Status) -> button::Style {
    match status {
        button::Status::Active => flat(Color { a: 0.12, ..DANGER }, DANGER),
        button::Status::Hovered | button::Status::Pressed => flat(DANGER, TEXT_PRIMARY),
        button::Status::Disabled => flat(Color::TRANSPARENT, TEXT_MUTED),
    }
}

pub fn subtle_button(_theme: &Theme, status: button::Status) -> button::Style {
    match status {
        button::Status::Active => flat(BG_HOVER, TEXT_PRIMARY),
        button::Status::Hovered => flat(HAIRLINE_STRONG, TEXT_PRIMARY),
        button::Status::Pressed => flat(HAIRLINE, TEXT_PRIMARY),
        button::Status::Disabled => flat(BG_ELEVATED, TEXT_MUTED),
    }
}

pub fn ghost_button(_theme: &Theme, status: button::Status) -> button::Style {
    match status {
        button::Status::Active => flat(Color::TRANSPARENT, TEXT_SECONDARY),
        button::Status::Hovered => flat(BG_HOVER, TEXT_PRIMARY),
        button::Status::Pressed => flat(HAIRLINE, TEXT_PRIMARY),
        button::Status::Disabled => flat(Color::TRANSPARENT, TEXT_MUTED),
    }
}

pub fn row_button(is_active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        if is_active {
            return flat(ACCENT_SOFT, ACCENT_HOVER);
        }
        match status {
            button::Status::Hovered | button::Status::Pressed => flat(BG_HOVER, TEXT_PRIMARY),
            _ => flat(Color::TRANSPARENT, TEXT_SECONDARY),
        }
    }
}

pub fn list_item_button(is_selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let bg = match (is_selected, status) {
            (true, _) => BG_HOVER,
            (false, button::Status::Hovered | button::Status::Pressed) => BG_ELEVATED,
            _ => Color::TRANSPARENT,
        };
        flat(bg, TEXT_PRIMARY)
    }
}

pub fn chip_button(is_active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let mut style = match (is_active, status) {
            (true, _) => flat(ACCENT_SOFT, ACCENT_HOVER),
            (false, button::Status::Hovered | button::Status::Pressed) => {
                flat(BG_HOVER, TEXT_PRIMARY)
            }
            _ => flat(Color::TRANSPARENT, TEXT_SECONDARY),
        };
        style.border = border::rounded(RADIUS).width(1.0).color(if is_active {
            Color { a: 0.35, ..ACCENT }
        } else {
            HAIRLINE
        });
        style
    }
}

pub fn switcher_pill(is_open: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let bg = match (is_open, status) {
            (true, _) | (false, button::Status::Hovered | button::Status::Pressed) => BG_HOVER,
            _ => BG_ELEVATED,
        };
        let mut style = flat(bg, TEXT_PRIMARY);
        style.border = border::rounded(RADIUS).width(1.0).color(if is_open {
            Color { a: 0.45, ..ACCENT }
        } else {
            HAIRLINE
        });
        style
    }
}

pub fn send_button(theme: &Theme, status: button::Status) -> button::Style {
    let mut style = primary_button(theme, status);
    style.border = border::rounded(8.0);
    style
}

pub fn stop_button(_theme: &Theme, status: button::Status) -> button::Style {
    let bg = match status {
        button::Status::Hovered | button::Status::Pressed => HAIRLINE_STRONG,
        _ => BG_HOVER,
    };
    let mut style = flat(bg, TEXT_PRIMARY);
    style.border = border::rounded(8.0);
    style
}

pub fn studio_text_input(_theme: &Theme, status: text_input::Status) -> text_input::Style {
    let border_color = match status {
        text_input::Status::Focused { .. } => Color { a: 0.6, ..ACCENT },
        text_input::Status::Hovered => HAIRLINE_STRONG,
        _ => HAIRLINE,
    };
    text_input::Style {
        background: Background::Color(BG_CODE),
        border: border::rounded(RADIUS).width(1.0).color(border_color),
        icon: TEXT_MUTED,
        placeholder: TEXT_MUTED,
        value: TEXT_PRIMARY,
        selection: Color { a: 0.3, ..ACCENT },
    }
}

pub fn composer_editor(_theme: &Theme, _status: text_editor::Status) -> text_editor::Style {
    text_editor::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: border::rounded(0.0),
        placeholder: TEXT_MUTED,
        value: TEXT_PRIMARY,
        selection: Color { a: 0.3, ..ACCENT },
    }
}

pub fn studio_pick_list(_theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let border_color = match status {
        pick_list::Status::Opened { .. } => Color { a: 0.6, ..ACCENT },
        pick_list::Status::Hovered => HAIRLINE_STRONG,
        pick_list::Status::Active => HAIRLINE,
    };
    pick_list::Style {
        text_color: TEXT_PRIMARY,
        placeholder_color: TEXT_MUTED,
        handle_color: TEXT_MUTED,
        background: Background::Color(BG_CODE),
        border: border::rounded(RADIUS).width(1.0).color(border_color),
    }
}

pub fn studio_slider(_theme: &Theme, status: slider::Status) -> slider::Style {
    let handle_color = match status {
        slider::Status::Hovered | slider::Status::Dragged => ACCENT_HOVER,
        slider::Status::Active => ACCENT,
    };
    slider::Style {
        rail: slider::Rail {
            backgrounds: (Background::Color(ACCENT), Background::Color(BG_HOVER)),
            width: 3.0,
            border: border::rounded(2.0),
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle { radius: 6.0 },
            background: Background::Color(handle_color),
            border_width: 2.0,
            border_color: BG_ELEVATED,
        },
    }
}

pub fn studio_scrollable(_theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let scroller_color = match status {
        scrollable::Status::Hovered { .. } | scrollable::Status::Dragged { .. } => HAIRLINE_STRONG,
        scrollable::Status::Active { .. } => HAIRLINE,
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
            background: Background::Color(BG_ELEVATED),
            border: border::rounded(RADIUS),
            shadow: Shadow::default(),
            icon: TEXT_PRIMARY,
        },
    }
}

pub fn studio_progress_bar(tint: Color) -> impl Fn(&Theme) -> progress_bar::Style {
    move |_theme: &Theme| progress_bar::Style {
        background: Background::Color(BG_HOVER),
        bar: Background::Color(tint),
        border: border::rounded(2.0),
    }
}
