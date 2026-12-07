use std::cell::Cell;

use iced::widget::{
    button, column, container, markdown, rich_text, row, rule, scrollable, space, text,
};
use iced::{Center, Color, Element, Fill, Font, Length};
use yali_core::MessageId;

use crate::icons::{Icon, icon};
use crate::message::UiMessage;
use crate::theme;

const PROSE_LINE_HEIGHT: text::LineHeight = text::LineHeight::Relative(1.48);
const CODE_LINE_HEIGHT: text::LineHeight = text::LineHeight::Relative(1.42);
const CODE_COPY_ICON_TINT: Color = Color::from_rgb(0.65, 0.70, 0.78);

pub(crate) struct StudioMarkdownViewer<'a> {
    pub message_id: &'a MessageId,
    pub copied_code: Option<&'a (MessageId, usize)>,
    pub code_counter: Cell<usize>,
}

impl<'a> StudioMarkdownViewer<'a> {
    pub(crate) fn new(
        message_id: &'a MessageId,
        copied_code: Option<&'a (MessageId, usize)>,
    ) -> Self {
        Self {
            message_id,
            copied_code,
            code_counter: Cell::new(0),
        }
    }
}

impl<'a> markdown::Viewer<'a, UiMessage> for StudioMarkdownViewer<'a> {
    fn on_link_click(url: markdown::Uri) -> UiMessage {
        UiMessage::MarkdownLinkClicked(url)
    }

    fn paragraph(
        &self,
        settings: markdown::Settings,
        md_text: &markdown::Text,
    ) -> Element<'a, UiMessage> {
        rich_text(md_text.spans(settings.style))
            .size(settings.text_size)
            .line_height(PROSE_LINE_HEIGHT)
            .on_link_click(Self::on_link_click)
            .into()
    }

    fn code_block(
        &self,
        settings: markdown::Settings,
        language: Option<&'a str>,
        _code: &'a str,
        lines: &'a [markdown::Text],
    ) -> Element<'a, UiMessage> {
        let code_index = self.code_counter.get();
        self.code_counter.set(code_index.saturating_add(1));
        let lang_label = normalize_language_label(language);
        let copied = self
            .copied_code
            .is_some_and(|(id, idx)| id == self.message_id && *idx == code_index);
        let header = code_block_header(self.message_id, code_index, lang_label, copied);
        let code_lines = column(lines.iter().map(|line| {
            rich_text(line.spans(settings.style))
                .on_link_click(Self::on_link_click)
                .font(settings.style.code_block_font)
                .size(settings.code_size)
                .line_height(CODE_LINE_HEIGHT)
                .into()
        }))
        .spacing(1);
        let body = scrollable(container(code_lines).padding([10, 14]))
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::default().width(6).scroller_width(6),
            ))
            .style(theme::studio_scrollable);
        container(column![
            header,
            rule::horizontal(1).style(theme::code_divider),
            body,
        ])
        .width(Fill)
        .style(theme::code_shell)
        .into()
    }

    fn quote(
        &self,
        settings: markdown::Settings,
        contents: &'a [markdown::Item],
    ) -> Element<'a, UiMessage> {
        let inner = markdown::items(self, settings, contents);
        container(
            row![
                rule::vertical(3).style(theme::blockquote_bar),
                container(inner).width(Fill),
            ]
            .spacing(theme::SPACE_MD)
            .height(Length::Shrink),
        )
        .width(Fill)
        .padding([8, 12])
        .style(theme::blockquote_shell)
        .into()
    }

    fn rule(&self, _settings: markdown::Settings) -> Element<'a, UiMessage> {
        rule::horizontal(1).style(theme::hairline).into()
    }

    fn table(
        &self,
        settings: markdown::Settings,
        columns: &'a [markdown::Column],
        rows: &'a [markdown::Row],
    ) -> Element<'a, UiMessage> {
        let table_settings = markdown::Settings {
            text_size: 13.5.into(),
            spacing: 14.0.into(),
            ..settings
        };
        let rendered = markdown::table(self, table_settings, columns, rows);
        container(rendered)
            .width(Fill)
            .padding([6, 10])
            .style(theme::table_shell)
            .into()
    }
}

fn code_block_header<'a>(
    message_id: &MessageId,
    code_index: usize,
    lang_label: &'a str,
    copied: bool,
) -> Element<'a, UiMessage> {
    let (copy_icon, copy_label, tint) = if copied {
        (Icon::Check, "Copied ✓", theme::SUCCESS)
    } else {
        (Icon::Copy, "Copy", CODE_COPY_ICON_TINT)
    };
    container(
        row![
            text(lang_label)
                .size(11)
                .font(Font::MONOSPACE)
                .color(CODE_COPY_ICON_TINT),
            space::horizontal(),
            button(
                row![
                    icon(copy_icon, 12.0, tint),
                    text(copy_label).size(11).font(theme::SEMIBOLD).color(tint),
                ]
                .spacing(5)
                .align_y(Center),
            )
            .padding([3, 8])
            .style(theme::code_copy_button)
            .on_press(UiMessage::CopyCode {
                message_id: message_id.clone(),
                code_index,
            }),
        ]
        .align_y(Center),
    )
    .width(Fill)
    .padding(theme::pad(5.0, 8.0, 5.0, 12.0))
    .style(theme::code_header)
    .into()
}

pub(crate) fn normalize_language_label(language: Option<&str>) -> &str {
    let raw = language
        .map(str::trim)
        .and_then(|s| {
            s.split(|c: char| c.is_whitespace() || c == ',' || c == '{')
                .next()
        })
        .unwrap_or("");
    if raw.is_empty() {
        return "text";
    }
    if raw.eq_ignore_ascii_case("rs") || raw.eq_ignore_ascii_case("rust") {
        "rust"
    } else if raw.eq_ignore_ascii_case("py")
        || raw.eq_ignore_ascii_case("python")
        || raw.eq_ignore_ascii_case("python3")
    {
        "python"
    } else if raw.eq_ignore_ascii_case("sh")
        || raw.eq_ignore_ascii_case("shell")
        || raw.eq_ignore_ascii_case("zsh")
        || raw.eq_ignore_ascii_case("bash")
    {
        "bash"
    } else if raw.eq_ignore_ascii_case("js") || raw.eq_ignore_ascii_case("javascript") {
        "javascript"
    } else if raw.eq_ignore_ascii_case("ts") || raw.eq_ignore_ascii_case("typescript") {
        "typescript"
    } else if raw.eq_ignore_ascii_case("json") || raw.eq_ignore_ascii_case("jsonc") {
        "json"
    } else if raw.eq_ignore_ascii_case("yml") || raw.eq_ignore_ascii_case("yaml") {
        "yaml"
    } else if raw.eq_ignore_ascii_case("md") || raw.eq_ignore_ascii_case("markdown") {
        "markdown"
    } else if raw.eq_ignore_ascii_case("c++") || raw.eq_ignore_ascii_case("cpp") {
        "cpp"
    } else if raw.eq_ignore_ascii_case("sql") {
        "sql"
    } else if raw.eq_ignore_ascii_case("toml") {
        "toml"
    } else if raw.eq_ignore_ascii_case("html") {
        "html"
    } else if raw.eq_ignore_ascii_case("css") {
        "css"
    } else {
        raw
    }
}

pub(crate) fn find_code_block_by_index(
    items: &[markdown::Item],
    target_index: usize,
) -> Option<&str> {
    let mut cursor = 0_usize;
    find_code_block_recursive(items, target_index, &mut cursor)
}

fn find_code_block_recursive<'a>(
    items: &'a [markdown::Item],
    target_index: usize,
    cursor: &mut usize,
) -> Option<&'a str> {
    for item in items {
        match item {
            markdown::Item::CodeBlock { code, .. } => {
                if *cursor == target_index {
                    return Some(code.as_str());
                }
                *cursor = cursor.saturating_add(1);
            }
            markdown::Item::Quote(inner) => {
                if let Some(found) = find_code_block_recursive(inner, target_index, cursor) {
                    return Some(found);
                }
            }
            markdown::Item::List { bullets, .. } => {
                for bullet in bullets {
                    let nested = match bullet {
                        markdown::Bullet::Point { items }
                        | markdown::Bullet::Task { items, .. } => items,
                    };
                    if let Some(found) = find_code_block_recursive(nested, target_index, cursor) {
                        return Some(found);
                    }
                }
            }
            markdown::Item::Heading(..)
            | markdown::Item::Paragraph(_)
            | markdown::Item::Image { .. }
            | markdown::Item::Rule
            | markdown::Item::Table { .. } => {}
        }
    }
    None
}
