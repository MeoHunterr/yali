use tokio::sync::mpsc;
use yali_core::{AppCommand, ThemeMode};

use crate::message::{ActiveView, CoordinatorCommand, CoordinatorEvent, ToastKind, UiMessage};
use crate::state::AppState;
use crate::views;

fn boot() -> (AppState, mpsc::UnboundedReceiver<CoordinatorCommand>) {
    let (tx, rx) = mpsc::unbounded_channel();
    (AppState::with_command_channel(tx), rx)
}

fn theme_commands(rx: &mut mpsc::UnboundedReceiver<CoordinatorCommand>) -> Vec<ThemeMode> {
    let mut out = Vec::new();
    while let Ok(cmd) = rx.try_recv() {
        if let CoordinatorCommand::Core(AppCommand::SetThemeMode { mode }) = cmd {
            out.push(mode);
        }
    }
    out
}

#[test]
fn boots_in_dark_mode_and_toggle_persists_through_coordinator() {
    let (mut state, mut rx) = boot();
    assert_eq!(state.theme_mode, ThemeMode::Dark);
    assert_eq!(state.theme().to_string(), "Yali Dark");

    let _ = state.update(UiMessage::ToggleTheme);
    assert_eq!(state.theme_mode, ThemeMode::Light);
    assert_eq!(state.theme().to_string(), "Yali Light");
    let _ = state.update(UiMessage::ToggleTheme);
    assert_eq!(state.theme_mode, ThemeMode::Dark);
    let _ = state.update(UiMessage::SetThemeMode(ThemeMode::Light));
    assert_eq!(state.theme_mode, ThemeMode::Light);

    assert_eq!(
        theme_commands(&mut rx),
        vec![ThemeMode::Light, ThemeMode::Dark, ThemeMode::Light]
    );
}

#[test]
fn loaded_theme_mode_applies_without_echoing_a_save() {
    let (mut state, mut rx) = boot();
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::ThemeModeLoaded(
        ThemeMode::Light,
    )));
    assert_eq!(state.theme_mode, ThemeMode::Light);
    assert!(theme_commands(&mut rx).is_empty());
}

#[test]
fn toasts_are_scoped_compacted_and_dismissable() {
    let (mut state, _rx) = boot();
    let long = format!("download failed:\n{}", "x".repeat(400));
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Error(long)));
    let toast = state.toast_for_active_view().cloned();
    assert!(matches!(&toast, Some(t) if t.kind == ToastKind::Error));
    let message = toast.map(|t| t.message).unwrap_or_default();
    assert!(message.chars().count() <= 181 && !message.contains('\n'));

    let _ = state.update(UiMessage::DismissBanner);
    assert!(state.toast_for_active_view().is_none());

    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Error(
        "boom".to_owned(),
    )));
    let _ = state.update(UiMessage::SwitchView(ActiveView::Server));
    assert!(state.toast_for_active_view().is_none());
}

#[test]
fn every_view_builds_in_both_themes_with_overlays_open() {
    let (mut state, _rx) = boot();
    let _ = state.update(UiMessage::ToggleDownloadDrawer);
    let _ = state.update(UiMessage::ToggleInspector);
    let views_to_check = [
        ActiveView::Chat,
        ActiveView::ModelSearch,
        ActiveView::Library,
        ActiveView::Server,
        ActiveView::Settings,
    ];
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let _ = state.update(UiMessage::SetThemeMode(mode));
        for target in views_to_check {
            let _ = state.update(UiMessage::SwitchView(target));
            let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Error(
                "a very long error message ".repeat(12),
            )));
            let _element = views::view(&state);
        }
    }
    let _ = state.update(UiMessage::ToggleModelSwitcher);
    let _element = views::view(&state);
}
