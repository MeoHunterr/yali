use std::collections::HashMap;
use std::time::{Duration, Instant};

use futures::StreamExt;
use yali_core::{CoreError, HubSearchQuery, HubSortOrder, ModelCapability};

use crate::client::HubClient;
use crate::parser::RawHfModel;

pub const BROWSE_CACHE_TTL: Duration = Duration::from_secs(300);
pub const MAX_BROWSE_CACHE_ENTRIES: usize = 24;
pub const MAX_BROWSE_CONCURRENCY: usize = 6;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HubBrowseOptions {
    pub refresh_seed: u32,
    pub bypass_cache: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct BrowseCacheKey {
    pub capability: Option<ModelCapability>,
    pub sort: HubSortOrder,
    pub rotation_bucket: u8,
}

#[derive(Debug, Clone)]
struct CachedBrowseBatch {
    fetched_at: Instant,
    items: Vec<RawHfModel>,
}

#[derive(Debug, Default)]
pub(crate) struct BrowseCache {
    entries: HashMap<BrowseCacheKey, CachedBrowseBatch>,
}

impl BrowseCache {
    pub(crate) fn get(&self, key: BrowseCacheKey, now: Instant) -> Option<Vec<RawHfModel>> {
        let entry = self.entries.get(&key)?;
        if now.saturating_duration_since(entry.fetched_at) <= BROWSE_CACHE_TTL {
            Some(entry.items.clone())
        } else {
            None
        }
    }

    pub(crate) fn insert(&mut self, key: BrowseCacheKey, items: Vec<RawHfModel>, now: Instant) {
        self.entries
            .retain(|_, v| now.saturating_duration_since(v.fetched_at) <= BROWSE_CACHE_TTL);
        if self.entries.len() >= MAX_BROWSE_CACHE_ENTRIES
            && let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, v)| v.fetched_at)
                .map(|(k, _)| *k)
        {
            self.entries.remove(&oldest_key);
        }
        self.entries.insert(
            key,
            CachedBrowseBatch {
                fetched_at: now,
                items,
            },
        );
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BrowseQuerySpec {
    pub search: Option<&'static str>,
    pub pipeline_tag: Option<&'static str>,
    pub sort: HubSortOrder,
    pub limit: u32,
}

pub(crate) fn build_browse_specs(
    capability: Option<ModelCapability>,
    sort: HubSortOrder,
    limit: u32,
    rotation_seed: u64,
) -> Vec<BrowseQuerySpec> {
    let family_sort = rotated_family_sort(sort, rotation_seed);
    match capability {
        None => default_browse_specs(sort, family_sort, limit, rotation_seed),
        Some(ModelCapability::Coding) => coding_browse_specs(sort, family_sort),
        Some(ModelCapability::Reasoning) => reasoning_browse_specs(sort, family_sort),
        Some(ModelCapability::Vision) => vision_browse_specs(sort, family_sort),
        Some(ModelCapability::ToolUse) => tool_use_browse_specs(sort, family_sort),
    }
}

fn rotated_family_sort(primary: HubSortOrder, rotation_seed: u64) -> HubSortOrder {
    match (primary, rotation_seed % 3) {
        (HubSortOrder::RecentlyUpdated, _) => HubSortOrder::RecentlyUpdated,
        (HubSortOrder::MostLikes, _) => HubSortOrder::MostLikes,
        (_, 1) => HubSortOrder::Trending,
        (_, 2) => HubSortOrder::MostLikes,
        _ => HubSortOrder::MostDownloads,
    }
}

fn default_browse_specs(
    sort: HubSortOrder,
    family_sort: HubSortOrder,
    limit: u32,
    rotation_seed: u64,
) -> Vec<BrowseQuerySpec> {
    let primary_limit = limit.clamp(20, 40);
    let secondary_sort = match (sort, rotation_seed % 2) {
        (HubSortOrder::Trending, 0) => HubSortOrder::RecentlyUpdated,
        (HubSortOrder::Trending, _) => HubSortOrder::MostLikes,
        _ => HubSortOrder::Trending,
    };
    let mut specs = vec![
        BrowseQuerySpec {
            search: None,
            pipeline_tag: Some("text-generation"),
            sort,
            limit: primary_limit,
        },
        BrowseQuerySpec {
            search: None,
            pipeline_tag: Some("text-generation"),
            sort: secondary_sort,
            limit: 18,
        },
    ];
    for term in ["llama-3", "gemma-3", "mistral", "deepseek", "phi-4", "qwen"] {
        specs.push(BrowseQuerySpec {
            search: Some(term),
            pipeline_tag: None,
            sort: family_sort,
            limit: 10,
        });
    }
    specs
}

fn map_search_specs(terms: &[(&'static str, HubSortOrder, u32)]) -> Vec<BrowseQuerySpec> {
    terms
        .iter()
        .map(|&(q, s, lim)| BrowseQuerySpec {
            search: Some(q),
            pipeline_tag: None,
            sort: s,
            limit: lim,
        })
        .collect()
}

fn coding_browse_specs(sort: HubSortOrder, family_sort: HubSortOrder) -> Vec<BrowseQuerySpec> {
    map_search_specs(&[
        ("coder", sort, 16),
        ("codestral", family_sort, 10),
        ("devstral", family_sort, 10),
        ("deepseek-coder", family_sort, 10),
        ("starcoder", family_sort, 10),
        ("yi-coder", family_sort, 10),
        ("qwen2.5-coder", family_sort, 10),
        ("qwen3-coder", sort, 10),
    ])
}

fn reasoning_browse_specs(sort: HubSortOrder, family_sort: HubSortOrder) -> Vec<BrowseQuerySpec> {
    map_search_specs(&[
        ("deepseek-r1", sort, 14),
        ("qwq", family_sort, 10),
        ("phi-4-reasoning", family_sort, 10),
        ("sky-t1", family_sort, 10),
        ("nemotron", family_sort, 10),
        ("openthinker", family_sort, 10),
        ("gemma", sort, 10),
        ("qwen3", family_sort, 12),
    ])
}

fn vision_browse_specs(sort: HubSortOrder, family_sort: HubSortOrder) -> Vec<BrowseQuerySpec> {
    let mut specs = vec![BrowseQuerySpec {
        search: None,
        pipeline_tag: Some("image-text-to-text"),
        sort,
        limit: 24,
    }];
    specs.extend(map_search_specs(&[
        ("gemma-3", family_sort, 10),
        ("pixtral", family_sort, 10),
        ("llava", family_sort, 10),
        ("minicpm-v", family_sort, 10),
        ("internvl", family_sort, 10),
        ("smolvlm", family_sort, 10),
        ("qwen2.5-vl", family_sort, 10),
        ("qwen3-vl", sort, 10),
    ]));
    specs
}

fn tool_use_browse_specs(sort: HubSortOrder, family_sort: HubSortOrder) -> Vec<BrowseQuerySpec> {
    map_search_specs(&[
        ("llama-3.1", family_sort, 12),
        ("hermes", family_sort, 10),
        ("mistral-nemo", family_sort, 10),
        ("command-r", family_sort, 10),
        ("hammer", family_sort, 10),
        ("watt-tool", family_sort, 10),
        ("functionary", family_sort, 10),
        ("qwen3", sort, 12),
    ])
}

impl HubClient {
    pub(crate) async fn fetch_live_browse_feed(
        &self,
        query: &HubSearchQuery,
        rotation_seed: u64,
        bypass_cache: bool,
    ) -> Result<Vec<RawHfModel>, CoreError> {
        let cache_key = BrowseCacheKey {
            capability: query.capability,
            sort: query.sort,
            rotation_bucket: (rotation_seed % 3) as u8,
        };
        if !bypass_cache && let Some(cached) = self.read_cached_browse(cache_key) {
            return Ok(cached);
        }

        let specs = build_browse_specs(query.capability, query.sort, query.limit, rotation_seed);
        let batches: Vec<Result<Vec<RawHfModel>, CoreError>> = futures::stream::iter(specs)
            .map(|spec| {
                self.fetch_search_page_with_pipeline(
                    spec.search,
                    spec.pipeline_tag,
                    spec.sort,
                    spec.limit,
                )
            })
            .buffer_unordered(MAX_BROWSE_CONCURRENCY)
            .collect()
            .await;

        let mut combined = Vec::new();
        let mut any_ok = false;
        let mut first_err: Option<CoreError> = None;
        for batch in batches {
            match batch {
                Ok(mut items) => {
                    any_ok = true;
                    combined.append(&mut items);
                }
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
            }
        }
        if !any_ok && let Some(err) = first_err {
            return Err(err);
        }
        self.write_cached_browse(cache_key, combined.clone());
        Ok(combined)
    }

    pub(crate) async fn fetch_staff_picks(
        &self,
        sort: HubSortOrder,
        limit: u32,
    ) -> Result<Vec<RawHfModel>, CoreError> {
        let per_query = (limit / 2).clamp(4, 25);
        let mut combined = Vec::new();
        for pick in self.staff_pick_queries() {
            let mut batch = self
                .fetch_search_page_with_pipeline(Some(pick), None, sort, per_query)
                .await?;
            combined.append(&mut batch);
        }
        Ok(combined)
    }

    fn read_cached_browse(&self, key: BrowseCacheKey) -> Option<Vec<RawHfModel>> {
        let guard = match self.browse_cache().read() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.get(key, Instant::now())
    }

    fn write_cached_browse(&self, key: BrowseCacheKey, items: Vec<RawHfModel>) {
        let mut guard = match self.browse_cache().write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.insert(key, items, Instant::now());
    }
}
