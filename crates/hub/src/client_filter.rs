use std::collections::HashSet;

use yali_core::{FitVerdict, HardwareProfile, HubModelSummary, HubSearchQuery, HubSortOrder};

use crate::modality::is_non_chat_model;
use crate::parser::{RawHfModel, parse_summary_with_fit_hint};
use crate::recommend::recommend_models_for_hardware_with_seed;

pub(crate) fn filter_raw_summaries(
    raw_items: &[RawHfModel],
    query: &HubSearchQuery,
    hardware: Option<&HardwareProfile>,
    exclude_non_chat: bool,
) -> Vec<HubModelSummary> {
    let mut seen = HashSet::new();
    let mut filtered = Vec::with_capacity(raw_items.len());
    for raw in raw_items {
        let arch = raw.architecture();
        if exclude_non_chat && is_non_chat_model(raw, arch.as_deref()) {
            continue;
        }
        let Ok((summary, min_bytes)) = parse_summary_with_fit_hint(raw) else {
            continue;
        };
        if !seen.insert(summary.repo_id.clone()) {
            continue;
        }
        if let Some(required_cap) = query.capability
            && !summary.capabilities.contains(&required_cap)
        {
            continue;
        }
        if query.fits_device_only
            && let (Some(hw), Some(bytes)) = (hardware, min_bytes)
            && !FitVerdict::evaluate(hw, bytes, None).fits_on_device()
        {
            continue;
        }
        filtered.push(summary);
    }
    filtered
}

pub(crate) fn truncate_preserving_recommendations(
    items: Vec<HubModelSummary>,
    limit: usize,
    hardware: Option<&HardwareProfile>,
    rotation_seed: u64,
) -> Vec<HubModelSummary> {
    if items.len() <= limit {
        return items;
    }
    let rec_ids: HashSet<String> =
        recommend_models_for_hardware_with_seed(&items, hardware, rotation_seed)
            .into_iter()
            .map(|s| s.repo_id.clone())
            .collect();
    let mut kept = Vec::with_capacity(limit);
    let mut deferred_recs = Vec::new();
    for item in items {
        if kept.len() < limit {
            kept.push(item);
        } else if rec_ids.contains(&item.repo_id) {
            deferred_recs.push(item);
        }
    }
    for rec in deferred_recs {
        if let Some(replace_pos) = kept.iter().rposition(|s| !rec_ids.contains(&s.repo_id)) {
            kept[replace_pos] = rec;
        }
    }
    kept
}

pub(crate) fn sort_summaries(items: &mut [HubModelSummary], sort: HubSortOrder) {
    match sort {
        HubSortOrder::Trending | HubSortOrder::MostDownloads => {
            items.sort_by(|a, b| {
                b.downloads
                    .cmp(&a.downloads)
                    .then_with(|| b.likes.cmp(&a.likes))
                    .then_with(|| a.repo_id.cmp(&b.repo_id))
            });
        }
        HubSortOrder::MostLikes => {
            items.sort_by(|a, b| {
                b.likes
                    .cmp(&a.likes)
                    .then_with(|| b.downloads.cmp(&a.downloads))
                    .then_with(|| a.repo_id.cmp(&b.repo_id))
            });
        }
        HubSortOrder::RecentlyUpdated => {
            items.sort_by(|a, b| {
                b.updated_at
                    .cmp(&a.updated_at)
                    .then_with(|| b.downloads.cmp(&a.downloads))
                    .then_with(|| a.repo_id.cmp(&b.repo_id))
            });
        }
    }
}

pub(crate) fn encode_uri_component(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for &byte in input.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }
    out
}
