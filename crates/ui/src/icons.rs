use std::sync::LazyLock;

use iced::widget::{Svg, svg};
use iced::{Color, Theme};

pub use crate::brand_icons::{brand_badge, verified_badge};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Chat,
    Search,
    Library,
    Server,
    Settings,
    SidebarToggle,
    Plus,
    Paperclip,
    ArrowUp,
    StopSquare,
    Cpu,
    Sparkles,
    Eye,
    Wrench,
    Code,
    Download,
    Pause,
    Play,
    Trash,
    Copy,
    Folder,
    Sliders,
    Refresh,
    Check,
    XClose,
    ChevronDown,
    ChevronRight,
    ExternalSplit,
    Fork,
    Eject,
    Pencil,
    Heart,
    Sun,
    Moon,
}

impl Icon {
    pub const ALL: [Self; 34] = [
        Self::Chat,
        Self::Search,
        Self::Library,
        Self::Server,
        Self::Settings,
        Self::SidebarToggle,
        Self::Plus,
        Self::Paperclip,
        Self::ArrowUp,
        Self::StopSquare,
        Self::Cpu,
        Self::Sparkles,
        Self::Eye,
        Self::Wrench,
        Self::Code,
        Self::Download,
        Self::Pause,
        Self::Play,
        Self::Trash,
        Self::Copy,
        Self::Folder,
        Self::Sliders,
        Self::Refresh,
        Self::Check,
        Self::XClose,
        Self::ChevronDown,
        Self::ChevronRight,
        Self::ExternalSplit,
        Self::Fork,
        Self::Eject,
        Self::Pencil,
        Self::Heart,
        Self::Sun,
        Self::Moon,
    ];

    fn geometry(self) -> &'static str {
        GEOMETRY.get(self as usize).copied().unwrap_or_default()
    }

    pub fn handle(self) -> svg::Handle {
        HANDLES
            .get(self as usize)
            .cloned()
            .unwrap_or_else(|| build_handle(self))
    }
}

const GEOMETRY: [&str; 34] = [
    r#"<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/>"#,
    r#"<circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/>"#,
    r#"<path d="m16 6 4 14"/><path d="M12 6v14"/><path d="M8 8v12"/><path d="M4 4v16"/>"#,
    r#"<rect x="3" y="3" width="18" height="7" rx="2"/><rect x="3" y="14" width="18" height="7" rx="2"/><path d="M7 6.5h.01M7 17.5h.01"/>"#,
    SETTINGS_GEOMETRY,
    r#"<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M9 3v18"/>"#,
    r#"<path d="M12 5v14M5 12h14"/>"#,
    r#"<path d="m21.44 11.05-9.19 9.19a6 6 0 0 1-8.49-8.49l8.57-8.57A4 4 0 1 1 18 8.84l-8.59 8.57a2 2 0 0 1-2.83-2.83l8.49-8.48"/>"#,
    r#"<path d="M12 19V5M5 12l7-7 7 7"/>"#,
    r#"<rect x="6" y="6" width="12" height="12" rx="2" fill="white"/>"#,
    r#"<rect x="5" y="5" width="14" height="14" rx="2"/><rect x="9" y="9" width="6" height="6" rx="1"/><path d="M9 2v3M15 2v3M9 19v3M15 19v3M2 9h3M2 15h3M19 9h3M19 15h3"/>"#,
    r#"<path d="M12 3l1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9z"/><path d="M19 15v4M17 17h4M5 3v3M3.5 4.5h3"/>"#,
    r#"<path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/>"#,
    r#"<path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94z"/>"#,
    r#"<path d="m16 18 6-6-6-6M8 6l-6 6 6 6"/>"#,
    r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><path d="m7 10 5 5 5-5"/><path d="M12 15V3"/>"#,
    r#"<path d="M9 5v14M15 5v14"/>"#,
    r#"<path d="M7 4.5v15l12-7.5z"/>"#,
    r#"<path d="M3 6h18"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/>"#,
    r#"<rect x="9" y="9" width="12" height="12" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>"#,
    r#"<path d="M4 20h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.7-.9l-.8-1.2A2 2 0 0 0 7.9 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2z"/>"#,
    r#"<path d="M4 21v-7M4 10V3M12 21v-9M12 8V3M20 21v-5M20 12V3M1 14h6M9 8h6M17 16h6"/>"#,
    r#"<path d="M21 12a9 9 0 0 1-15.5 6.2L3 16"/><path d="M3 21v-5h5"/><path d="M3 12a9 9 0 0 1 15.5-6.2L21 8"/><path d="M21 3v5h-5"/>"#,
    r#"<path d="M20 6 9 17l-5-5"/>"#,
    r#"<path d="M18 6 6 18M6 6l12 12"/>"#,
    r#"<path d="m6 9 6 6 6-6"/>"#,
    r#"<path d="m9 18 6-6-6-6"/>"#,
    r#"<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M15 3v18"/>"#,
    r#"<circle cx="12" cy="18" r="2.5"/><circle cx="6" cy="6" r="2.5"/><circle cx="18" cy="6" r="2.5"/><path d="M18 8.5v1.5a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V8.5"/><path d="M12 12v3.5"/>"#,
    r#"<path d="M5 19h14"/><path d="M12 5l7 9H5z"/>"#,
    r#"<path d="M17 3a2.85 2.85 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5z"/>"#,
    r#"<path d="M19 14c1.5-1.5 3-3.2 3-5.5A5.5 5.5 0 0 0 16.5 3c-1.8 0-3 .5-4.5 2-1.5-1.5-2.7-2-4.5-2A5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4 3 5.5l7 7z"/>"#,
    r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"/>"#,
    r#"<path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9z"/>"#,
];

const SETTINGS_GEOMETRY: &str = r#"<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/>"#;

static HANDLES: LazyLock<Vec<svg::Handle>> =
    LazyLock::new(|| Icon::ALL.iter().map(|icon| build_handle(*icon)).collect());

/// Stroke width 2.25 on a 24-unit viewBox renders as a 1.5px line at 16px and ~1.7px at 18px.
fn build_handle(icon: Icon) -> svg::Handle {
    let document = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2.25" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
        icon.geometry()
    );
    svg::Handle::from_memory(document.into_bytes())
}

const BRAND_MARK_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M12 1.6 21 6.8 12 12 3 6.8z" fill="#FBBF24"/><path d="M3 6.8 12 12v10.4L3 17.2z" fill="#F59E0B"/><path d="M21 6.8 12 12v10.4l9-5.2z" fill="#B45309"/><path d="M12 1.6 21 6.8v10.4L12 22.4 3 17.2V6.8z" fill="none" stroke="#FCD34D" stroke-opacity="0.55" stroke-width="0.8" stroke-linejoin="round"/></svg>"##;

static BRAND_HANDLE: LazyLock<svg::Handle> =
    LazyLock::new(|| svg::Handle::from_memory(BRAND_MARK_SVG.as_bytes()));

pub fn brand_mark<'a>(size: f32) -> Svg<'a, Theme> {
    svg(BRAND_HANDLE.clone()).width(size).height(size)
}

pub fn icon<'a>(kind: Icon, size: f32, tint: Color) -> Svg<'a, Theme> {
    svg(kind.handle())
        .width(size)
        .height(size)
        .style(move |_theme: &Theme, _status| svg::Style { color: Some(tint) })
}

#[cfg(test)]
mod tests {
    use super::Icon;

    #[test]
    fn every_icon_has_a_unique_well_formed_handle() {
        let mut seen = std::collections::HashSet::new();
        for (index, icon) in Icon::ALL.into_iter().enumerate() {
            assert_eq!(icon as usize, index);
            let geometry = icon.geometry();
            assert!(geometry.starts_with('<') && geometry.ends_with("/>"));
            assert!(geometry.is_ascii());
            assert!(seen.insert(geometry), "duplicate geometry for {icon:?}");
            let _ = icon.handle();
        }
        assert_eq!(seen.len(), Icon::ALL.len());
    }
}
