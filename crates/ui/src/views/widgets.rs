use iced::widget::{
    Space, button, column, container, row, rule, space, text, tooltip as tooltip_widget,
};
use iced::{Center, Color, Element, Fill, Theme};

use crate::icons::{Icon, icon};
use crate::message::UiMessage;
use crate::theme;

pub type ButtonStyle = fn(&Theme, button::Status) -> button::Style;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Primary,
    Subtle,
    Ghost,
    Danger,
}

impl Tone {
    pub fn style(self) -> ButtonStyle {
        match self {
            Self::Primary => theme::primary_button,
            Self::Subtle => theme::subtle_button,
            Self::Ghost => theme::ghost_button,
            Self::Danger => theme::danger_button,
        }
    }

    fn icon_tint(self, enabled: bool) -> Color {
        match (self, enabled) {
            (_, false) => theme::TEXT_MUTED,
            (Self::Primary, true) => theme::ON_ACCENT,
            (Self::Danger, true) => theme::DANGER,
            (Self::Subtle, true) => theme::TEXT_PRIMARY,
            (Self::Ghost, true) => theme::TEXT_SECONDARY,
        }
    }
}

pub const HEADER_HEIGHT: f32 = 48.0;

pub fn hairline_h<'a>() -> Element<'a, UiMessage> {
    rule::horizontal(1).style(theme::hairline).into()
}

pub fn hairline_v<'a>() -> Element<'a, UiMessage> {
    rule::vertical(1).style(theme::hairline).into()
}

pub fn with_tooltip<'a>(
    content: impl Into<Element<'a, UiMessage>>,
    tip: impl text::IntoFragment<'a>,
    position: tooltip_widget::Position,
) -> Element<'a, UiMessage> {
    tooltip_widget(
        content,
        container(text(tip).size(11.5)).padding([4, 8]),
        position,
    )
    .gap(6)
    .style(theme::tooltip_box)
    .into()
}

pub fn icon_button<'a>(
    kind: Icon,
    tip: &'a str,
    on_press: Option<UiMessage>,
) -> Element<'a, UiMessage> {
    let tint = if on_press.is_some() {
        theme::TEXT_SECONDARY
    } else {
        theme::TEXT_MUTED
    };
    let btn = button(
        container(icon(kind, theme::ICON_MD, tint))
            .center_x(28)
            .center_y(28),
    )
    .padding(0)
    .style(theme::ghost_button)
    .on_press_maybe(on_press);
    with_tooltip(btn, tip, tooltip_widget::Position::Bottom)
}

pub fn icon_label_button<'a>(
    kind: Icon,
    label: impl text::IntoFragment<'a>,
    tone: Tone,
    on_press: Option<UiMessage>,
) -> Element<'a, UiMessage> {
    let tint = tone.icon_tint(on_press.is_some());
    button(
        row![icon(kind, theme::ICON_SM, tint), text(label).size(12.5)]
            .spacing(6)
            .align_y(Center),
    )
    .padding([6, 11])
    .style(tone.style())
    .on_press_maybe(on_press)
    .into()
}

pub fn text_button<'a>(
    label: impl text::IntoFragment<'a>,
    tone: Tone,
    on_press: Option<UiMessage>,
) -> Element<'a, UiMessage> {
    button(text(label).size(12.5))
        .padding([6, 12])
        .style(tone.style())
        .on_press_maybe(on_press)
        .into()
}

pub fn section_label<'a>(label: &'a str) -> Element<'a, UiMessage> {
    text(label)
        .size(11)
        .font(theme::SEMIBOLD)
        .color(theme::TEXT_MUTED)
        .into()
}

pub fn tag<'a>(label: impl text::IntoFragment<'a>, tint: Color) -> Element<'a, UiMessage> {
    container(text(label).size(10.5).font(iced::Font::MONOSPACE))
        .padding([2, 6])
        .style(theme::pill(tint))
        .into()
}

pub fn icon_tag<'a>(
    kind: Icon,
    label: impl text::IntoFragment<'a>,
    tint: Color,
) -> Element<'a, UiMessage> {
    container(
        row![icon(kind, 11.0, tint), text(label).size(10.5)]
            .spacing(4)
            .align_y(Center),
    )
    .padding([2, 6])
    .style(theme::pill(tint))
    .into()
}

pub fn dot<'a>(tint: Color) -> Element<'a, UiMessage> {
    container(Space::new().width(7).height(7))
        .style(theme::status_dot(tint))
        .into()
}

pub fn view_header<'a>(
    title: impl text::IntoFragment<'a>,
    subtitle: Option<String>,
    trailing: Element<'a, UiMessage>,
) -> Element<'a, UiMessage> {
    let mut title_row = row![text(title).size(14).font(theme::SEMIBOLD)]
        .spacing(theme::SPACE_SM)
        .align_y(Center);
    if let Some(sub) = subtitle {
        title_row = title_row.push(text(sub).size(12).color(theme::TEXT_MUTED));
    }
    column![
        container(
            row![title_row, space::horizontal(), trailing]
                .spacing(theme::SPACE_SM)
                .align_y(Center),
        )
        .width(Fill)
        .height(HEADER_HEIGHT)
        .padding([0.0, theme::SPACE_XL])
        .center_y(HEADER_HEIGHT),
        hairline_h(),
    ]
    .into()
}

pub fn empty_state<'a>(kind: Icon, title: &'a str, body: &'a str) -> Element<'a, UiMessage> {
    container(
        column![
            icon(kind, 22.0, theme::TEXT_MUTED),
            text(title).size(14).color(theme::TEXT_PRIMARY),
            text(body)
                .size(12.5)
                .color(theme::TEXT_MUTED)
                .align_x(Center),
        ]
        .spacing(theme::SPACE_SM)
        .align_x(Center)
        .max_width(420),
    )
    .width(Fill)
    .padding([theme::SPACE_XL * 2.0, theme::SPACE_LG])
    .center_x(Fill)
    .into()
}

pub fn labeled_field<'a>(
    label: &'a str,
    field: impl Into<Element<'a, UiMessage>>,
) -> Element<'a, UiMessage> {
    column![
        text(label).size(12).color(theme::TEXT_SECONDARY),
        field.into()
    ]
    .spacing(6)
    .width(Fill)
    .into()
}

pub fn truncate(raw: &str, max_chars: usize) -> String {
    if raw.chars().count() <= max_chars {
        return raw.to_owned();
    }
    let mut out: String = raw.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}
