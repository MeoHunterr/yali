use iced::widget::{
    Space, button, column, container, mouse_area, opaque, row, scrollable, space, text,
};
use iced::{Alignment, Center, Element, Fill, Font, Padding};
use yali_core::{BackendKind, ModelDescriptor};

use crate::icons::{Icon, icon};
use crate::layout_state::model_badge;
use crate::message::{ActiveView, ModelChoice, UiMessage, format_bytes_gib};
use crate::state::AppState;
use crate::theme;
use crate::views::chat::header::TOOLBAR_HEIGHT;
use crate::views::chat::switcher_preload;
use crate::views::widgets::{
    TOP_BAR_HEIGHT, Tone, action_icon_button, hairline_h, icon_label_button, section_label,
    split_row, wrapped,
};

const PANEL_WIDTH: f32 = 480.0;
const LIST_MAX_HEIGHT: f32 = 240.0;
const LIST_EXPANDED_HEIGHT: f32 = 360.0;

pub fn backdrop<'a>() -> Element<'a, UiMessage> {
    opaque(
        mouse_area(Space::new().width(Fill).height(Fill))
            .on_press(UiMessage::CloseModelSwitcher)
            .on_scroll(|_| UiMessage::Ignore),
    )
}

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let header = row![
        section_label("SELECT A MODEL TO LOAD"),
        space::horizontal(),
        text("Ctrl+L")
            .size(10.5)
            .font(Font::MONOSPACE)
            .color(theme::p().text_muted),
    ]
    .align_y(Center)
    .padding([theme::SPACE_XS, theme::SPACE_SM]);

    let preload_section = switcher_preload::view(state);
    let list_height = if preload_section.is_some() {
        LIST_MAX_HEIGHT
    } else {
        LIST_EXPANDED_HEIGHT
    };
    let mut body = column![header, model_list(state, list_height)]
        .spacing(theme::SPACE_SM)
        .width(Fill);
    if let Some(configurator) = preload_section {
        body = body.push(hairline_h()).push(configurator);
    }
    body = body.push(hairline_h()).push(footer(state));

    let panel = opaque(
        container(body)
            .width(PANEL_WIDTH)
            .padding(theme::SPACE_SM)
            .style(theme::popover),
    );

    container(panel)
        .width(Fill)
        .align_x(Alignment::Center)
        .padding(Padding {
            top: TOP_BAR_HEIGHT + 1.0 + theme::SPACE_MD + TOOLBAR_HEIGHT + 4.0,
            ..Padding::ZERO
        })
        .into()
}

fn model_list(state: &AppState, max_height: f32) -> Element<'_, UiMessage> {
    if state.models.is_empty() {
        container(
            text("No models registered yet. Download one from Model Search or add a local GGUF in Library.")
                .size(12.5)
                .color(theme::p().text_muted),
        )
        .padding(theme::SPACE_MD)
        .into()
    } else {
        let active_id = state.active_model_id.as_deref();
        let preload_id = state.preload.draft.as_ref().map(|d| d.model_id.as_str());
        let rows = state.models.iter().map(|m| {
            model_row(
                m,
                active_id == Some(m.id.as_str()),
                preload_id == Some(m.id.as_str()),
            )
        });
        container(scrollable(column(rows).spacing(2).width(Fill)).style(theme::studio_scrollable))
            .max_height(max_height)
            .into()
    }
}

fn footer(state: &AppState) -> Element<'_, UiMessage> {
    let mut footer = row![icon_label_button(
        Icon::Search,
        "Browse models",
        Tone::Ghost,
        Some(UiMessage::SwitchView(ActiveView::ModelSearch)),
    )]
    .spacing(theme::SPACE_SM)
    .align_y(Center);
    footer = footer.push(space::horizontal());
    if state.active_model_id.is_some() {
        footer = footer.push(icon_label_button(
            Icon::Eject,
            "Eject",
            Tone::Danger,
            Some(UiMessage::EjectModel),
        ));
    }
    footer.into()
}

fn model_meta(model: &ModelDescriptor) -> String {
    let backend = match model.backend {
        BackendKind::LlamaServerLocal => "Local GGUF",
        BackendKind::Ollama => "Ollama",
        BackendKind::OpenAiCompatible => "OpenAI-compatible",
    };
    match &model.gguf {
        Some(gguf) => format!(
            "{backend} · {} · {:.1}B · {} ctx",
            format_bytes_gib(gguf.file_size_bytes),
            gguf.parameter_count as f64 / 1e9,
            gguf.context_length
        ),
        None => backend.to_owned(),
    }
}

fn model_row(
    model: &ModelDescriptor,
    is_active: bool,
    is_preload_selected: bool,
) -> Element<'_, UiMessage> {
    let is_local_gguf = model.backend == BackendKind::LlamaServerLocal && model.gguf.is_some();
    let highlighted = is_active || is_preload_selected;
    let title_color = if is_preload_selected {
        theme::WARNING
    } else if is_active {
        theme::p().accent_hover
    } else {
        theme::p().text
    };
    let on_press = if is_local_gguf {
        UiMessage::SelectPreloadModel(model.id.clone())
    } else {
        UiMessage::SelectActiveModel(ModelChoice::from_descriptor(model))
    };

    let main_btn = button(split_row(
        column![
            wrapped(&model.display_name).size(13).color(title_color),
            wrapped(model_meta(model))
                .size(11)
                .color(theme::p().text_muted),
        ]
        .spacing(2),
        model_row_trailing(model, is_active),
    ))
    .width(Fill)
    .padding([7, 10])
    .style(theme::row_button(highlighted))
    .on_press(on_press);

    if !is_local_gguf {
        return main_btn.into();
    }
    row![
        main_btn,
        action_icon_button(
            Icon::Zap,
            "Quick load with current settings",
            Some(UiMessage::QuickLoadModel(model.id.clone())),
        ),
    ]
    .spacing(4)
    .align_y(Center)
    .into()
}

fn model_row_trailing(model: &ModelDescriptor, is_active: bool) -> Element<'_, UiMessage> {
    let mut trailing = row![].spacing(6).align_y(Center);
    if model.is_vision_capable() {
        trailing = trailing.push(icon(Icon::Eye, 13.0, theme::p().text_muted));
    }
    if model.supports_reasoning {
        trailing = trailing.push(icon(Icon::Sparkles, 13.0, theme::p().text_muted));
    }
    trailing = trailing.push(
        container(text(model_badge(model)).size(10.5).font(Font::MONOSPACE))
            .padding([1, 6])
            .style(theme::neutral_pill),
    );
    if is_active {
        trailing = trailing.push(icon(Icon::Check, theme::ICON_SM, theme::p().accent));
    }
    trailing.into()
}
