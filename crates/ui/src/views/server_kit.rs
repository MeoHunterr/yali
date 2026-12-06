use iced::widget::{button, column, container, row, text};
use iced::{Element, Fill, Font};

use crate::icons::Icon;
use crate::message::{ServerSnippetTab, UiMessage};
use crate::server_snippets::render_server_snippet;
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{Tone, card, icon_label_button, single_line, wrapped};

pub(crate) fn quick_start_snippets_card(state: &AppState) -> Element<'_, UiMessage> {
    let pal = theme::p();
    let active_tab = state.server.snippet_tab;
    let model = state.preferred_server_model_id().unwrap_or("your-model-id");
    let has_key = state.server.effective_api_key().is_some();
    let preview = render_server_snippet(
        active_tab,
        state.server.effective_port(),
        model,
        state.server.effective_api_key(),
        true,
    );

    let tabs = row(ServerSnippetTab::ALL.into_iter().map(|tab| {
        button(single_line(tab.label()).size(11.5).font(theme::SEMIBOLD))
            .padding([4, 10])
            .style(theme::chip_button(tab == active_tab))
            .on_press(UiMessage::SelectServerSnippetTab(tab))
            .into()
    }))
    .spacing(6)
    .wrap();

    let copy_btn = icon_label_button(
        if state.server.copied_snippet {
            Icon::Check
        } else {
            Icon::Copy
        },
        if state.server.copied_snippet {
            "Copied"
        } else {
            "Copy snippet"
        },
        Tone::Subtle,
        Some(UiMessage::CopyServerSnippet),
    );

    let code_box = container(
        text(preview)
            .size(11.5)
            .font(Font::MONOSPACE)
            .wrapping(text::Wrapping::WordOrGlyph)
            .color(pal.text),
    )
    .width(Fill)
    .padding([10, 12])
    .style(theme::recessed_box);

    let mut body = column![tabs, code_box].spacing(theme::SPACE_SM);
    if has_key {
        body = body.push(
            wrapped("Bearer token is masked above; Copy snippet includes the live key.")
                .size(11)
                .color(pal.text_muted),
        );
    }

    card("Quick-Start Snippets", Some(copy_btn), body)
}
