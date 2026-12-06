use std::sync::LazyLock;

use iced::Theme;
use iced::widget::{Svg, svg};
use yali_core::ModelBrand;

const VERIFIED_CHECK_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="10.2" fill="#3B82F6"/><path d="M7.7 12.3 10.6 15.2 16.5 9.1" fill="none" stroke="#FFFFFF" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/></svg>"##;

static VERIFIED_HANDLE: LazyLock<svg::Handle> =
    LazyLock::new(|| svg::Handle::from_memory(VERIFIED_CHECK_SVG.as_bytes()));

static MODEL_BRAND_HANDLES: LazyLock<[svg::Handle; 12]> =
    LazyLock::new(|| ModelBrand::ALL.map(build_brand_handle));

fn brand_spec(brand: ModelBrand) -> (&'static str, &'static str) {
    match brand {
        ModelBrand::Qwen => (
            "#8B5CF6",
            r##"<polygon points="12,5 18,8.5 18,15.5 12,19 6,15.5 6,8.5" fill="none" stroke="#A78BFA" stroke-width="1.7" stroke-linejoin="round"/><circle cx="12" cy="12" r="2.3" fill="#DDD6FE"/><path d="M14.2 14.2 17.3 17.3" stroke="#A78BFA" stroke-width="1.8" stroke-linecap="round"/>"##,
        ),
        ModelBrand::Google => (
            "#3B82F6",
            r##"<path d="M12 4.5 14.2 9.8 19.5 12 14.2 14.2 12 19.5 9.8 14.2 4.5 12 9.8 9.8Z" fill="#60A5FA"/>"##,
        ),
        ModelBrand::Meta => (
            "#0EA5E9",
            r##"<path d="M7.2 9.2c-1.8 0-3 1.3-3 2.8s1.2 2.8 3 2.8c2 0 3.3-2.2 4.8-4.6 1.5 2.4 2.8 4.6 4.8 4.6 1.8 0 3-1.3 3-2.8s-1.2-2.8-3-2.8c-2 0-3.3 2.2-4.8 4.6-1.5-2.4-2.8-4.6-4.8-4.6Z" fill="none" stroke="#38BDF8" stroke-width="1.9" stroke-linejoin="round"/>"##,
        ),
        ModelBrand::DeepSeek => (
            "#6366F1",
            r##"<path d="M5.5 13.8c2.2-4.6 7.8-6.4 12.2-3.4-2.6.4-4.7 2.1-5.8 4.7-2.2.8-4.5.3-6.4-1.3Z" fill="#818CF8"/><circle cx="16.8" cy="7.5" r="1.6" fill="#C7D2FE"/>"##,
        ),
        ModelBrand::Mistral => (
            "#F97316",
            r##"<rect x="5.5" y="6" width="3" height="12" rx="0.8" fill="#FB923C"/><rect x="15.5" y="6" width="3" height="12" rx="0.8" fill="#FB923C"/><rect x="8.5" y="9" width="3" height="3.2" fill="#FDBA74"/><rect x="12.5" y="9" width="3" height="3.2" fill="#FDBA74"/><rect x="10.5" y="12.2" width="3" height="3.2" fill="#FED7AA"/>"##,
        ),
        ModelBrand::Microsoft => (
            "#06B6D4",
            r##"<rect x="5.8" y="5.8" width="5.4" height="5.4" rx="1" fill="#22D3EE"/><rect x="12.8" y="5.8" width="5.4" height="5.4" rx="1" fill="#67E8F9"/><rect x="5.8" y="12.8" width="5.4" height="5.4" rx="1" fill="#67E8F9"/><rect x="12.8" y="12.8" width="5.4" height="5.4" rx="1" fill="#22D3EE"/>"##,
        ),
        ModelBrand::Unsloth => (
            "#10B981",
            r##"<path d="M13.4 4.8 7 13h4.5l-.9 6.2L17 11h-4.5Z" fill="#34D399"/>"##,
        ),
        ModelBrand::Ggml => (
            "#F59E0B",
            r##"<path d="M12 5.2 18.2 8.8v6.4L12 18.8 5.8 15.2V8.8Z" fill="none" stroke="#FBBF24" stroke-width="1.7" stroke-linejoin="round"/><path d="M5.8 8.8 12 12.4l6.2-3.6M12 12.4v6.4" fill="none" stroke="#FCD34D" stroke-width="1.5"/>"##,
        ),
        ModelBrand::Bartowski => (
            "#EC4899",
            r##"<path d="M12 5.2 18 9.2 12 13.2 6 9.2Z" fill="#F472B6"/><path d="m6 13.2 6 4 6-4" fill="none" stroke="#F9A8D4" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"##,
        ),
        ModelBrand::Nvidia => (
            "#84CC16",
            r##"<path d="M5.2 12c2.1-3.8 5.2-5.4 8.8-4.8 2.5.4 4.3 2.1 4.8 4.8-1.8 3.4-4.9 5-8.6 4.6-2.5-.3-4.1-1.9-5-4.6Z" fill="none" stroke="#A3E635" stroke-width="1.8"/><circle cx="12.4" cy="12" r="2.1" fill="#BEF264"/>"##,
        ),
        ModelBrand::Cohere => (
            "#14B8A6",
            r##"<circle cx="9.2" cy="10" r="3" fill="#2DD4BF"/><circle cx="14.8" cy="14" r="3" fill="#5EEAD4"/><path d="M11.5 11.5 12.5 12.5" stroke="#99F6E4" stroke-width="2" stroke-linecap="round"/>"##,
        ),
        ModelBrand::Community => (
            "#94A3B8",
            r##"<circle cx="12" cy="7" r="2.1" fill="#CBD5E1"/><circle cx="7.4" cy="15.5" r="2.1" fill="#CBD5E1"/><circle cx="16.6" cy="15.5" r="2.1" fill="#CBD5E1"/><path d="M12 9.1 8.6 13.8M12 9.1l3.4 4.7M9.5 15.5h5" stroke="#94A3B8" stroke-width="1.5"/>"##,
        ),
    }
}

fn build_brand_handle(brand: ModelBrand) -> svg::Handle {
    let (tint, emblem) = brand_spec(brand);
    let doc = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="1" y="1" width="22" height="22" rx="6" fill="{tint}" fill-opacity="0.16" stroke="{tint}" stroke-opacity="0.36" stroke-width="1"/>{emblem}</svg>"##
    );
    svg::Handle::from_memory(doc.into_bytes())
}

pub fn brand_badge<'a>(brand: ModelBrand, size: f32) -> Svg<'a, Theme> {
    let handle = MODEL_BRAND_HANDLES
        .get(brand as usize)
        .cloned()
        .unwrap_or_else(|| build_brand_handle(brand));
    svg(handle).width(size).height(size)
}

pub fn verified_badge<'a>(size: f32) -> Svg<'a, Theme> {
    svg(VERIFIED_HANDLE.clone()).width(size).height(size)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use yali_core::ModelBrand;

    use super::{VERIFIED_CHECK_SVG, brand_badge, brand_spec, verified_badge};

    #[test]
    fn every_model_brand_and_verified_badge_has_unique_valid_svg() {
        assert!(VERIFIED_CHECK_SVG.contains("#3B82F6"));
        let _ = verified_badge(14.0);
        let mut seen = HashSet::new();
        for (idx, brand) in ModelBrand::ALL.into_iter().enumerate() {
            assert_eq!(brand as usize, idx);
            let (tint, emblem) = brand_spec(brand);
            assert!(tint.starts_with('#') && emblem.starts_with('<'));
            assert!(seen.insert(emblem), "duplicate brand emblem for {brand:?}");
            let _ = brand_badge(brand, 22.0);
        }
    }
}
