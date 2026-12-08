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
    use std::io::Read;

    use super::{
        APP_ID, BRAND_MARK_SVG, WINDOW_ICON_SIZE, encode_ico, encode_png, rasterize_rgba,
        window_icon,
    };

    fn ieee_crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFF_u32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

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
    fn encode_png_streams_valid_zlib_idat_crc32_and_scanlines() {
        for size in [32_u32, 48, 64, 128, 256] {
            let png = encode_png(size);
            assert_eq!(&png[0..8], b"\x89PNG\r\n\x1a\n");

            let mut pos = 8_usize;
            let mut idat = Vec::new();
            let mut saw_iend = false;
            while pos < png.len() {
                let len = u32::from_be_bytes([png[pos], png[pos + 1], png[pos + 2], png[pos + 3]])
                    as usize;
                let kind = &png[pos + 4..pos + 8];
                let data = &png[pos + 8..pos + 8 + len];
                let crc_stored = u32::from_be_bytes([
                    png[pos + 8 + len],
                    png[pos + 9 + len],
                    png[pos + 10 + len],
                    png[pos + 11 + len],
                ]);
                assert_eq!(crc_stored, ieee_crc32(&png[pos + 4..pos + 8 + len]));
                if kind == b"IHDR" {
                    assert_eq!(&data[0..4], &size.to_be_bytes());
                    assert_eq!(&data[4..8], &size.to_be_bytes());
                    assert_eq!(&data[8..13], &[8, 6, 0, 0, 0]);
                } else if kind == b"IDAT" {
                    idat.extend_from_slice(data);
                } else if kind == b"IEND" {
                    saw_iend = true;
                }
                pos += 12 + len;
            }
            assert!(saw_iend);
            assert_eq!(idat[0], 0x78);
            assert_eq!(u16::from_be_bytes([idat[0], idat[1]]) % 31, 0);

            let mut decoded = Vec::new();
            let read_res =
                flate2::read::ZlibDecoder::new(idat.as_slice()).read_to_end(&mut decoded);
            assert!(read_res.is_ok());

            let stride = (size as usize) * 4 + 1;
            assert_eq!(decoded.len(), stride * (size as usize));
            for y in 0..(size as usize) {
                assert_eq!(decoded[y * stride], 0);
            }
            let mid = (size as usize / 2) * stride + 1 + (size as usize / 2) * 4;
            assert_eq!(&decoded[mid..mid + 4], &[217, 119, 6, 255]);
        }
    }

    #[test]
    fn canonical_svg_and_multi_size_ico_match_amber_cube() {
        assert_eq!(APP_ID, "io.github.meohunterr.yali");
        assert!(BRAND_MARK_SVG.contains(r#"width="256" height="256" viewBox="0 0 256 256""#));
        assert!(BRAND_MARK_SVG.contains("<polygon"));
        assert!(!BRAND_MARK_SVG.contains("<style"));
        assert!(!BRAND_MARK_SVG.contains("<filter"));
        assert!(BRAND_MARK_SVG.contains("#FBBF24"));

        let ico = encode_ico(&[16, 32, 48, 256]);
        assert_eq!(
            include_bytes!("../../../packaging/windows/yali.ico").as_slice(),
            ico.as_slice()
        );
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
