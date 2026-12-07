mod appearance;
mod catalog;
mod general;
mod hardware;
mod integrations;
mod model_defaults;
mod runtime;
mod sidebar;

use iced::widget::{Space, button, checkbox, column, container, row, text_input};
use iced::{Center, Element, Fill, Length};

use catalog::SETTINGS_CARDS;
pub use catalog::matching_settings_card_ids;

use crate::icons::{Icon, icon};
use crate::message::{SettingsAction, UiMessage};
use crate::settings_state::{SettingsCategory, settings_card_matches};
use crate::state::AppState;
use crate::theme;
use crate::views::widgets::{
    Tone, empty_state, icon_label_button, scroll_page, single_line, split_row, text_button,
    two_column, wrapped,
};

pub fn view(state: &AppState) -> Element<'_, UiMessage> {
    let header = settings_header(state);
    let rail = category_rail(
        state.settings_ui.active_tab,
        !state.settings_ui.filter_query.trim().is_empty(),
    );
    let left = cards_column(state);
    let right = sidebar::view(state);
    let body = column![rail, two_column(left, right, (7, 3))]
        .spacing(theme::GRID_GAP)
        .width(Fill)
        .into();
    scroll_page(header, body)
}

fn settings_header(state: &AppState) -> Element<'_, UiMessage> {
    let pal = theme::p();
    let search = row![
        icon(Icon::Search, theme::ICON_SM, pal.text_muted),
        text_input("Filter settings…", &state.settings_ui.filter_query)
            .on_input(|q| UiMessage::Settings(SettingsAction::FilterChanged(q)))
            .size(12.5)
            .padding([6, 10])
            .width(Length::Fixed(240.0))
            .style(theme::studio_text_input),
    ]
    .spacing(6)
    .align_y(Center);

    let mut actions = row![search].spacing(theme::SPACE_SM).align_y(Center);
    if !state.settings_ui.filter_query.trim().is_empty() {
        actions = actions.push(text_button(
            "Clear",
            Tone::Ghost,
            Some(UiMessage::Settings(SettingsAction::ClearFilter)),
        ));
    }
    actions = actions
        .push(text_button(
            "Reset defaults",
            Tone::Ghost,
            Some(UiMessage::Settings(SettingsAction::ResetDefaults)),
        ))
        .push(icon_label_button(
            Icon::Refresh,
            "Re-probe hardware",
            Tone::Subtle,
            Some(UiMessage::ProbeHardware),
        ));

    split_row(single_line("Settings").size(20).font(theme::BOLD), actions)
}

fn category_rail(active: SettingsCategory, filtering: bool) -> Element<'static, UiMessage> {
    let pills = SettingsCategory::ALL
        .iter()
        .map(|cat| category_pill(*cat, !filtering && *cat == active));
    container(row(pills).spacing(2).align_y(Center).wrap())
        .padding(3)
        .width(Length::Shrink)
        .style(theme::nav_track)
        .into()
}

fn category_pill(cat: SettingsCategory, is_active: bool) -> Element<'static, UiMessage> {
    let pal = theme::p();
    let (tint, font) = if is_active {
        (pal.text, theme::BOLD)
    } else {
        (pal.text_secondary, theme::SEMIBOLD)
    };
    let mut content = row![].spacing(6).align_y(Center);
    if is_active {
        content = content
            .push(container(Space::new().width(6).height(6)).style(theme::status_dot(pal.accent)));
    }
    content = content.push(single_line(cat.label()).size(12.5).font(font).color(tint));
    button(content)
        .padding([6, 12])
        .style(theme::nav_pill(is_active))
        .on_press(UiMessage::Settings(SettingsAction::SelectCategory(cat)))
        .into()
}

fn cards_column(state: &AppState) -> Element<'_, UiMessage> {
    let query = state.settings_ui.filter_query.trim();
    let mut col = column![].spacing(theme::GRID_GAP).width(Fill);
    let mut count = 0_usize;

    for meta in SETTINGS_CARDS {
        let include = if query.is_empty() {
            meta.category == state.settings_ui.active_tab
        } else {
            settings_card_matches(query, meta.keywords)
        };
        if include {
            col = col.push(render_card_by_id(state, meta.id));
            count += 1;
        }
    }
    if count == 0 {
        return empty_state(
            Icon::Search,
            "No matching settings",
            "Try another keyword like 'ttl', 'font', 'guardrail', or 'token'.",
        );
    }
    col.into()
}

fn render_card_by_id<'a>(state: &'a AppState, id: &'static str) -> Element<'a, UiMessage> {
    match id {
        "app_info" => general::app_info_card(state),
        "workflow" => general::workflow_card(state),
        "storage" => general::storage_card(state),
        "theme" => appearance::theme_card(state),
        "typography" => appearance::typography_card(state),
        "streaming_ux" => appearance::streaming_ux_card(state),
        "context_policy" => model_defaults::context_policy_card(state),
        "generation_defaults" => model_defaults::generation_defaults_card(state),
        "vision_limits" => model_defaults::vision_limits_card(state),
        "runtime_engine" => runtime::engine_card(state),
        "lifecycle_ttl" => runtime::lifecycle_ttl_card(state),
        "engine_logs" => runtime::engine_logs_card(state),
        "hardware_threads" => hardware::hardware_threads_card(state),
        "vram_saver" => hardware::vram_saver_card(state),
        "memory_guardrail" => hardware::memory_guardrail_card(state),
        "hf_integration" => integrations::hf_card(state),
        "remote_providers" => integrations::remote_providers_card(state),
        "local_server_defaults" => integrations::local_server_card(state),
        _ => Space::new().into(),
    }
}

pub(crate) fn studio_input<'a>(
    placeholder: &'a str,
    value: &'a str,
    on_input: impl Fn(String) -> UiMessage + 'a,
) -> text_input::TextInput<'a, UiMessage> {
    text_input(placeholder, value)
        .on_input(on_input)
        .size(12.5)
        .padding([8, 10])
        .style(theme::studio_text_input)
}

pub(crate) fn setting_toggle<'a>(
    checked: bool,
    label: &'a str,
    hint: &'a str,
    on_toggle: impl Fn(bool) -> UiMessage + 'a,
) -> Element<'a, UiMessage> {
    column![
        checkbox(checked)
            .label(label)
            .size(16)
            .text_size(12.5)
            .style(theme::studio_checkbox)
            .on_toggle(on_toggle),
        wrapped(hint).size(11).color(theme::p().text_muted),
    ]
    .spacing(3)
    .into()
}
