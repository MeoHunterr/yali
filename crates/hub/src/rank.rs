use std::collections::{HashMap, VecDeque};

use yali_core::{HubModelSummary, HubSortOrder};

use crate::brand::is_official_lab_author;
use crate::family::{
    ModelFamily, canonical_browse_stem, deterministic_rotation_jitter, infer_model_family,
    is_merge_spam, spam_penalty,
};

pub fn deduplicate_by_canonical_stem(items: Vec<HubModelSummary>) -> Vec<HubModelSummary> {
    let mut best_by_stem: HashMap<String, (usize, HubModelSummary)> = HashMap::new();
    for (idx, item) in items.into_iter().enumerate() {
        let stem = canonical_browse_stem(&item.display_name);
        match best_by_stem.get(&stem) {
            Some((_, existing))
                if representative_quality(existing) >= representative_quality(&item) => {}
            _ => {
                best_by_stem.insert(stem, (idx, item));
            }
        }
    }
    let mut ordered: Vec<(usize, HubModelSummary)> = best_by_stem.into_values().collect();
    ordered.sort_by_key(|(idx, _)| *idx);
    ordered.into_iter().map(|(_, item)| item).collect()
}

pub fn interleave_browse_results(
    items: Vec<HubModelSummary>,
    sort: HubSortOrder,
    rotation_seed: u64,
) -> Vec<HubModelSummary> {
    let mut clean = Vec::with_capacity(items.len());
    let mut spam = Vec::new();
    for item in items {
        if is_merge_spam(&item) {
            spam.push(item);
        } else {
            clean.push(item);
        }
    }

    let mut family_queues = build_family_queues(clean, sort, rotation_seed);
    let total = spam.len() + family_queues.iter().map(|(_, q)| q.len()).sum::<usize>();
    let mut out = Vec::with_capacity(total);
    loop {
        let mut progressed = false;
        for (_, queue) in &mut family_queues {
            if let Some(item) = queue.pop_front() {
                out.push(item);
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }

    spam.sort_by(|a, b| {
        b.downloads
            .cmp(&a.downloads)
            .then_with(|| b.likes.cmp(&a.likes))
            .then_with(|| a.repo_id.cmp(&b.repo_id))
    });
    out.extend(spam);
    out
}

fn build_family_queues(
    clean: Vec<HubModelSummary>,
    sort: HubSortOrder,
    rotation_seed: u64,
) -> Vec<(f64, VecDeque<HubModelSummary>)> {
    let mut buckets: HashMap<ModelFamily, Vec<(f64, HubModelSummary)>> = HashMap::new();
    for item in clean {
        let family = infer_model_family(&item);
        let score = browse_rank_score(&item, sort, rotation_seed);
        buckets.entry(family).or_default().push((score, item));
    }

    let mut queues: Vec<(f64, VecDeque<HubModelSummary>)> = buckets
        .into_iter()
        .map(|(family, mut entries)| {
            sort_family_bucket(&mut entries, sort);
            let top_score = entries.first().map_or(0.0, |(s, _)| *s);
            let family_jitter = deterministic_rotation_jitter(family.label(), rotation_seed) * 4.0;
            let queue: VecDeque<HubModelSummary> = entries.into_iter().map(|(_, s)| s).collect();
            (top_score + family_jitter, queue)
        })
        .collect();
    queues.sort_by(|(sa, qa), (sb, qb)| {
        sb.total_cmp(sa).then_with(|| {
            qa.front()
                .map(|s| s.repo_id.as_str())
                .cmp(&qb.front().map(|s| s.repo_id.as_str()))
        })
    });
    queues
}

fn representative_quality(summary: &HubModelSummary) -> (u8, u8, u8, u64, u64) {
    let clean = u8::from(!is_merge_spam(summary));
    let verified = u8::from(summary.is_verified);
    let official = u8::from(is_official_lab_author(&summary.author));
    (clean, verified, official, summary.downloads, summary.likes)
}

fn sort_family_bucket(entries: &mut [(f64, HubModelSummary)], sort: HubSortOrder) {
    match sort {
        HubSortOrder::RecentlyUpdated => {
            entries.sort_by(|(sa, a), (sb, b)| {
                b.updated_at
                    .cmp(&a.updated_at)
                    .then_with(|| sb.total_cmp(sa))
                    .then_with(|| a.repo_id.cmp(&b.repo_id))
            });
        }
        _ => {
            entries.sort_by(|(sa, a), (sb, b)| {
                sb.total_cmp(sa)
                    .then_with(|| b.downloads.cmp(&a.downloads))
                    .then_with(|| a.repo_id.cmp(&b.repo_id))
            });
        }
    }
}

fn browse_rank_score(summary: &HubModelSummary, sort: HubSortOrder, rotation_seed: u64) -> f64 {
    let dl = ((summary.downloads as f64) + 1.0).log10();
    let lk = ((summary.likes as f64) + 1.0).log10();
    let verified = if summary.is_verified { 12.0 } else { 0.0 };
    let official = if is_official_lab_author(&summary.author) {
        4.0
    } else {
        0.0
    };
    let jitter = deterministic_rotation_jitter(&summary.repo_id, rotation_seed);
    let base = match sort {
        HubSortOrder::Trending => dl * 6.0 + lk * 5.0 + jitter * 5.5,
        HubSortOrder::MostDownloads => dl * 18.0 + lk * 2.0 + jitter * 2.0,
        HubSortOrder::MostLikes => lk * 18.0 + dl * 2.0 + jitter * 2.0,
        HubSortOrder::RecentlyUpdated => dl * 4.0 + lk * 3.0 + jitter * 3.5,
    };
    base + verified + official - spam_penalty(summary)
}
