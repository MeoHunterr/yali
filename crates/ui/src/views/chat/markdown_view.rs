use std::cell::Cell;

use iced::widget::{button, column, container, markdown, row, space, text};
use iced::{Center, Element, Fill, Font};
use yali_core::MessageId;

use crate::icons::{Icon, icon};
use crate::message::UiMessage;
use crate::theme;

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

    fn code_block(
        &self,
        settings: markdown::Settings,
        language: Option<&'a str>,
        _code: &'a str,
        lines: &'a [markdown::Text],
    ) -> Element<'a, UiMessage> {
        let code_index = self.code_counter.get();
        self.code_counter.set(code_index.saturating_add(1));
        let lang_label = language.filter(|s| !s.is_empty()).unwrap_or("code");
        let copied = self
            .copied_code
            .is_some_and(|(id, idx)| id == self.message_id && *idx == code_index);
        let (copy_icon, copy_label) = if copied {
            (Icon::Check, "Copied")
        } else {
            (Icon::Copy, "Copy")
        };
        let header = container(
            row![
                text(lang_label).size(11).font(Font::MONOSPACE),
                space::horizontal(),
                button(
                    row![
                        icon(copy_icon, 12.0, theme::p().text_secondary),
                        text(copy_label).size(11)
                    ]
                    .spacing(5)
                    .align_y(Center),
                )
                .padding([3, 8])
                .style(theme::ghost_button)
                .on_press(UiMessage::CopyCode {
                    message_id: self.message_id.clone(),
                    code_index,
                }),
            ]
            .align_y(Center),
        )
        .width(Fill)
        .padding(theme::pad(4.0, 6.0, 0.0, 12.0))
        .style(theme::code_header);

        let body = markdown::code_block(settings, lines, Self::on_link_click);
        container(column![header, container(body).padding([0, 4])])
            .width(Fill)
            .style(theme::code_shell)
            .into()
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
