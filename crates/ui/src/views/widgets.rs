use iced::widget::{
    Space, Text, button, column, container, row, rule, scrollable, text, tooltip as tooltip_widget,
};
use iced::{Center, Color, Element, Fill, FillPortion, Length, Theme};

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
            (_, false) => theme::p().text_muted,
            (Self::Primary, true) => theme::p().on_accent,
            (Self::Danger, true) => theme::DANGER,
            (Self::Subtle, true) => theme::p().text,
            (Self::Ghost, true) => theme::p().text_secondary,
        }
    }
}

pub const HEADER_HEIGHT: f32 = 48.0;
pub const TOP_BAR_HEIGHT: f32 = 58.0;

pub fn hairline_h<'a>() -> Element<'a, UiMessage> {
    rule::horizontal(1).style(theme::hairline).into()
}

pub fn hairline_v<'a>() -> Element<'a, UiMessage> {
    rule::vertical(1).style(theme::hairline).into()
}

pub fn wrapped<'a>(content: impl text::IntoFragment<'a>) -> Text<'a> {
    text(content).wrapping(text::Wrapping::WordOrGlyph)
}

pub fn single_line<'a>(content: impl text::IntoFragment<'a>) -> Text<'a> {
    text(content).wrapping(text::Wrapping::None)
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
        theme::p().text_secondary
    } else {
        theme::p().text_muted
    };
    let btn = button(
        container(icon(kind, theme::ICON_MD, tint))
            .center_x(30)
            .center_y(30),
    )
    .padding(0)
    .style(theme::ghost_button)
    .on_press_maybe(on_press);
    with_tooltip(btn, tip, tooltip_widget::Position::Bottom)
}

pub fn action_icon_button<'a>(
    kind: Icon,
    tip: &'a str,
    on_press: Option<UiMessage>,
) -> Element<'a, UiMessage> {
    let tint = if on_press.is_some() {
        theme::p().text_secondary
    } else {
        theme::p().text_muted
    };
    let btn = button(
        container(icon(kind, theme::ICON_SM, tint))
            .center_x(24)
            .center_y(24),
    )
    .padding(0)
    .style(theme::ghost_button)
    .on_press_maybe(on_press);
    with_tooltip(btn, tip, tooltip_widget::Position::Top)
}

pub fn icon_label_button<'a>(
    kind: Icon,
    label: impl text::IntoFragment<'a>,
    tone: Tone,
    on_press: Option<UiMessage>,
) -> Element<'a, UiMessage> {
    let tint = tone.icon_tint(on_press.is_some());
    button(
        row![
            icon(kind, theme::ICON_SM, tint),
            single_line(label).size(12.5).font(theme::SEMIBOLD)
        ]
        .spacing(6)
        .align_y(Center),
    )
    .padding([7, 12])
    .style(tone.style())
    .on_press_maybe(on_press)
    .into()
}

pub fn text_button<'a>(
    label: impl text::IntoFragment<'a>,
    tone: Tone,
    on_press: Option<UiMessage>,
) -> Element<'a, UiMessage> {
    button(single_line(label).size(12.5).font(theme::SEMIBOLD))
        .padding([7, 12])
        .style(tone.style())
        .on_press_maybe(on_press)
        .into()
}

pub fn section_label<'a>(label: &'a str) -> Element<'a, UiMessage> {
    text(label)
        .size(11)
        .font(theme::SEMIBOLD)
        .color(theme::p().text_muted)
        .into()
}

pub fn tag<'a>(label: impl text::IntoFragment<'a>, tint: Color) -> Element<'a, UiMessage> {
    container(single_line(label).size(10.5).font(iced::Font::MONOSPACE))
        .padding([2, 8])
        .style(theme::pill(tint))
        .into()
}

pub fn icon_tag<'a>(
    kind: Icon,
    label: impl text::IntoFragment<'a>,
    tint: Color,
) -> Element<'a, UiMessage> {
    container(
        row![icon(kind, 11.0, tint), single_line(label).size(10.5)]
            .spacing(4)
            .align_y(Center),
    )
    .padding([2, 8])
    .style(theme::pill(tint))
    .into()
}

pub fn dot<'a>(tint: Color) -> Element<'a, UiMessage> {
    container(Space::new().width(7).height(7))
        .style(theme::status_dot(tint))
        .into()
}

pub fn status_pill<'a>(label: impl text::IntoFragment<'a>, tint: Color) -> Element<'a, UiMessage> {
    container(
        row![
            dot(tint),
            single_line(label).size(11.5).font(theme::SEMIBOLD)
        ]
        .spacing(6)
        .align_y(Center),
    )
    .padding([3, 10])
    .style(theme::pill(tint))
    .into()
}

pub fn count_pill<'a>(label: impl text::IntoFragment<'a>) -> Element<'a, UiMessage> {
    container(single_line(label).size(11).font(theme::SEMIBOLD))
        .padding([2, 9])
        .style(theme::neutral_pill)
        .into()
}

pub fn split_row<'a>(
    info: impl Into<Element<'a, UiMessage>>,
    controls: impl Into<Element<'a, UiMessage>>,
) -> Element<'a, UiMessage> {
    row![
        container(info).width(Fill).clip(true),
        container(controls).width(Length::Shrink),
    ]
    .spacing(theme::SPACE_MD)
    .align_y(Center)
    .into()
}

pub fn page_header<'a>(
    title: &'a str,
    badge: Option<Element<'a, UiMessage>>,
    actions: impl Into<Element<'a, UiMessage>>,
) -> Element<'a, UiMessage> {
    let mut left = row![single_line(title).size(20).font(theme::BOLD)]
        .spacing(theme::SPACE_MD)
        .align_y(Center);
    if let Some(extra) = badge {
        left = left.push(extra);
    }
    split_row(left, actions)
}

pub fn card<'a>(
    title: &'a str,
    trailing: Option<Element<'a, UiMessage>>,
    body: impl Into<Element<'a, UiMessage>>,
) -> Element<'a, UiMessage> {
    card_sized(title, trailing, body, Length::Shrink)
}

pub fn card_sized<'a>(
    title: &'a str,
    trailing: Option<Element<'a, UiMessage>>,
    body: impl Into<Element<'a, UiMessage>>,
    height: Length,
) -> Element<'a, UiMessage> {
    let heading = single_line(title).size(13.5).font(theme::SEMIBOLD);
    let header: Element<'a, UiMessage> = match trailing {
        Some(extra) => split_row(heading, extra),
        None => heading.into(),
    };
    container(column![header, body.into()].spacing(theme::SPACE_MD))
        .width(Fill)
        .height(height)
        .padding(theme::SPACE_LG)
        .style(theme::card)
        .into()
}

pub fn two_column<'a>(
    left: impl Into<Element<'a, UiMessage>>,
    right: impl Into<Element<'a, UiMessage>>,
    portions: (u16, u16),
) -> Element<'a, UiMessage> {
    row![
        container(left).width(FillPortion(portions.0)),
        container(right).width(FillPortion(portions.1)),
    ]
    .spacing(theme::GRID_GAP)
    .width(Fill)
    .into()
}

pub fn scroll_page<'a>(
    header: Element<'a, UiMessage>,
    body: Element<'a, UiMessage>,
) -> Element<'a, UiMessage> {
    scrollable(
        column![header, body]
            .spacing(theme::GRID_GAP)
            .padding([theme::SPACE_XL, theme::SPACE_XL])
            .width(Fill),
    )
    .height(Fill)
    .style(theme::studio_scrollable)
    .into()
}

pub fn empty_state<'a>(kind: Icon, title: &'a str, body: &'a str) -> Element<'a, UiMessage> {
    container(
        column![
            icon(kind, 26.0, theme::p().text_muted),
            text(title)
                .size(14)
                .font(theme::SEMIBOLD)
                .color(theme::p().text),
            wrapped(body)
                .size(12.5)
                .color(theme::p().text_muted)
                .align_x(Center),
        ]
        .spacing(theme::SPACE_SM)
        .align_x(Center)
        .max_width(420),
    )
    .width(Fill)
    .padding([theme::SPACE_XL * 1.5, theme::SPACE_LG])
    .center_x(Fill)
    .into()
}

pub fn labeled_field<'a>(
    label: &'a str,
    field: impl Into<Element<'a, UiMessage>>,
) -> Element<'a, UiMessage> {
    column![
        single_line(label).size(12).color(theme::p().text_secondary),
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

pub fn elide_middle(raw: &str, max_chars: usize) -> String {
    let total = raw.chars().count();
    if total <= max_chars || max_chars < 5 {
        return truncate(raw, max_chars);
    }
    let keep = max_chars - 1;
    let head = keep / 2;
    let tail = keep - head;
    let start: String = raw.chars().take(head).collect();
    let end: String = raw.chars().skip(total - tail).collect();
    format!("{start}…{end}")
}
