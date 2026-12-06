pub use crate::icon_raster::{encode_ico, encode_png, rasterize_rgba};

pub const APP_ID: &str = "io.github.meohunterr.yali";
pub const WINDOW_ICON_SIZE: u32 = 64;
pub const BRAND_MARK_SVG: &str =
    include_str!("../../../packaging/linux/io.github.meohunterr.yali.svg");

pub fn window_icon() -> Option<iced::window::Icon> {
    let rgba = rasterize_rgba(WINDOW_ICON_SIZE);
    iced::window::icon::from_rgba(rgba, WINDOW_ICON_SIZE, WINDOW_ICON_SIZE).ok()
}

#[cfg(test)]
mod tests {
    use super::{
        APP_ID, BRAND_MARK_SVG, WINDOW_ICON_SIZE, encode_ico, encode_png, rasterize_rgba,
        window_icon,
    };

    #[test]
    fn window_icon_renders_non_transparent_amber_cube_pixels() {
        let icon = window_icon();
        assert!(icon.is_some());
        let Some(icon) = icon else {
            return;
        };
        let (rgba, size) = icon.into_raw();
        assert_eq!(size.width, WINDOW_ICON_SIZE);
        assert_eq!(size.height, WINDOW_ICON_SIZE);
        assert_eq!(
            rgba.len(),
            (WINDOW_ICON_SIZE * WINDOW_ICON_SIZE * 4) as usize
        );

        assert_eq!(&rgba[0..4], &[0, 0, 0, 0]);

        let top_idx =
            (((WINDOW_ICON_SIZE / 4) * WINDOW_ICON_SIZE + (WINDOW_ICON_SIZE / 2)) * 4) as usize;
        assert_eq!(&rgba[top_idx..top_idx + 4], &[251, 191, 36, 255]);

        let left_idx = (((WINDOW_ICON_SIZE * 5 / 8) * WINDOW_ICON_SIZE
            + (WINDOW_ICON_SIZE * 5 / 16))
            * 4) as usize;
        assert_eq!(&rgba[left_idx..left_idx + 4], &[245, 158, 11, 255]);

        let right_idx = (((WINDOW_ICON_SIZE * 5 / 8) * WINDOW_ICON_SIZE
            + (WINDOW_ICON_SIZE * 11 / 16))
            * 4) as usize;
        assert_eq!(&rgba[right_idx..right_idx + 4], &[217, 119, 6, 255]);

        let opaque_count = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 0)
            .count();
        assert!(opaque_count > 1_000);
        assert_eq!(rasterize_rgba(128).len(), 128 * 128 * 4);
    }

    #[test]
    fn canonical_svg_png_and_multi_size_ico_match_amber_cube() {
        assert_eq!(APP_ID, "io.github.meohunterr.yali");
        assert!(BRAND_MARK_SVG.contains(r#"width="256" height="256" viewBox="0 0 256 256""#));
        assert!(BRAND_MARK_SVG.contains("<polygon"));
        assert!(!BRAND_MARK_SVG.contains("<style"));
        assert!(!BRAND_MARK_SVG.contains("<filter"));
        assert!(BRAND_MARK_SVG.contains("#FBBF24"));
        assert!(BRAND_MARK_SVG.contains("#F59E0B"));
        assert!(BRAND_MARK_SVG.contains("#D97706"));
        assert!(BRAND_MARK_SVG.contains("#FCD34D"));

        for size in [48_u32, 128, 256] {
            let png = encode_png(size);
            assert!(png.len() > 32);
            assert_eq!(&png[0..8], b"\x89PNG\r\n\x1a\n");
            assert_eq!(&png[12..16], b"IHDR");
            assert_eq!(&png[16..20], &size.to_be_bytes());
            assert_eq!(&png[20..24], &size.to_be_bytes());
            assert_eq!(&png[png.len() - 8..png.len() - 4], b"IEND");
        }

        let ico = encode_ico(&[16, 32, 48, 256]);
        assert!(ico.len() > 6 + 4 * 16);
        assert_eq!(&ico[0..6], &[0, 0, 1, 0, 4, 0]);
        assert_eq!(ico[6], 16);
        assert_eq!(ico[22], 32);
        assert_eq!(ico[38], 48);
        assert_eq!(ico[54], 0);
    }

    #[test]
    fn window_settings_binds_icon_and_linux_app_id() {
        let settings = crate::window_settings();
        assert!(settings.icon.is_some());
        assert!(!settings.exit_on_close_request);
        assert_eq!(settings.size, iced::Size::new(1280.0, 820.0));
        #[cfg(target_os = "linux")]
        assert_eq!(settings.platform_specific.application_id, APP_ID);
    }
}
