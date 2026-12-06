use iced::overlay::menu;
use iced::widget::{
    checkbox, container, pick_list, progress_bar, scrollable, slider, text_editor, text_input,
};
use iced::{Background, Color, Shadow, Theme, Vector, border};

use super::{RADIUS, RADIUS_PILL, p};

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

pub fn studio_text_editor(_theme: &Theme, status: text_editor::Status) -> text_editor::Style {
    let pal = p();
    let border_color = match status {
        text_editor::Status::Focused { .. } => Color {
            a: 0.7,
            ..pal.accent
        },
        text_editor::Status::Hovered => pal.border_strong,
        _ => pal.border,
    };
    text_editor::Style {
        background: Background::Color(pal.recessed),
        border: border::rounded(RADIUS).width(1.0).color(border_color),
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

pub fn studio_menu(_theme: &Theme) -> menu::Style {
    let pal = p();
    menu::Style {
        background: Background::Color(pal.surface),
        border: border::rounded(RADIUS).width(1.0).color(pal.border_strong),
        text_color: pal.text,
        selected_text_color: pal.accent_hover,
        selected_background: Background::Color(pal.accent_soft),
        shadow: Shadow {
            color: pal.shadow,
            offset: Vector::new(0.0, 6.0),
            blur_radius: 18.0,
        },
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
