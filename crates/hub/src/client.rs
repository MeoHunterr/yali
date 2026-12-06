use std::collections::HashSet;
use std::fmt;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, USER_AGENT};
use yali_core::{
    CoreError, FitVerdict, HardwareProfile, HubModelDetails, HubModelSummary, HubSearchQuery,
    HubSortOrder, validate_relative_filename, validate_repo_id,
};

use crate::error::HubError;
use crate::http::{
    DEFAULT_CONNECT_TIMEOUT, MAX_README_RESPONSE_BYTES, YALI_USER_AGENT, build_http_client,
    decode_json_response, is_https_or_loopback_http, read_bounded_bytes,
};
use crate::parser::{RawHfModel, parse_model_details, parse_summary_with_fit_hint};
use crate::recommend::rank_query_results;

pub const DEFAULT_HUB_BASE_URL: &str = "https://huggingface.co";
pub const STAFF_PICK_QUERIES: &[&str] = &[
    "Qwen2.5-GGUF",
    "Llama-3.3-GGUF",
    "DeepSeek-R1-GGUF",
    "gemma-3-GGUF",
];

#[derive(Clone)]
pub struct HubClientConfig {
    pub base_url: String,
    pub hf_token: Option<String>,
    pub timeout: Duration,
    pub staff_pick_queries: Vec<String>,
}

impl fmt::Debug for HubClientConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubClientConfig")
            .field("base_url", &self.base_url)
            .field("hf_token", &self.hf_token.as_ref().map(|_| "<redacted>"))
            .field("timeout", &self.timeout)
            .field("staff_pick_queries", &self.staff_pick_queries)
            .finish()
    }
}

impl Default for HubClientConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_HUB_BASE_URL.to_owned(),
            hf_token: None,
            timeout: Duration::from_secs(30),
            staff_pick_queries: Vec::new(),
        }
    }
}

#[derive(Clone)]
pub struct HubClient {
    http: reqwest::Client,
    request_timeout: Duration,
    base_url: String,
    hf_token: Arc<RwLock<Option<String>>>,
    staff_pick_queries: Vec<String>,
}

impl fmt::Debug for HubClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubClient")
            .field("request_timeout", &self.request_timeout)
            .field("base_url", &self.base_url)
            .field("hf_token", &self.hf_token().as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

impl HubClient {
    pub fn new(config: HubClientConfig) -> Result<Self, CoreError> {
        let trimmed_url = config.base_url.trim().trim_end_matches('/').to_owned();
        if trimmed_url.is_empty() {
            return Err(CoreError::Validation(
                "hub base_url must not be empty".to_owned(),
            ));
        }
        let connect_timeout = config.timeout.min(DEFAULT_CONNECT_TIMEOUT);
        let http = build_http_client(connect_timeout, config.timeout)?;
        let clean_token = config
            .hf_token
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty());

        Ok(Self {
            http,
            request_timeout: config.timeout,
            base_url: trimmed_url,
            hf_token: Arc::new(RwLock::new(clean_token)),
            staff_pick_queries: config.staff_pick_queries,
        })
    }

    pub fn set_hf_token(&self, token: Option<String>) {
        let clean = token.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
        let mut guard = match self.hf_token.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = clean;
    }

    pub fn hf_token(&self) -> Option<String> {
        let guard = match self.hf_token.read() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.clone()
    }

    pub(crate) fn http_client(&self) -> &reqwest::Client {
        &self.http
    }

    pub async fn search_models(
        &self,
        query: &HubSearchQuery,
        hardware: Option<&HardwareProfile>,
    ) -> Result<Vec<HubModelSummary>, CoreError> {
        query.validate()?;
        let trimmed = query.query.trim();
        let used_staff_picks = trimmed.is_empty() && !self.staff_pick_queries.is_empty();
        let raw_items = if trimmed.is_empty() {
            if used_staff_picks {
                self.fetch_staff_picks(query.sort, query.limit).await?
            } else {
                self.fetch_live_browse_feed(query.sort, query.limit).await?
            }
        } else {
            let fetch_limit = query.limit.clamp(1, 100).max(query.limit.min(60));
            self.fetch_search_page(Some(trimmed), query.sort, fetch_limit)
                .await?
        };

        let mut filtered = filter_raw_summaries(&raw_items, query, hardware);
        if !trimmed.is_empty() {
            rank_query_results(&mut filtered, trimmed);
        } else if used_staff_picks || query.sort != HubSortOrder::Trending {
            sort_summaries(&mut filtered, query.sort);
        }
        filtered.truncate(usize::try_from(query.limit).unwrap_or(usize::MAX));
        Ok(filtered)
    }

    pub async fn fetch_model_details(
        &self,
        repo_id: &str,
        hardware: Option<&HardwareProfile>,
    ) -> Result<HubModelDetails, CoreError> {
        validate_repo_id(repo_id)?;
        let (author, name) = repo_id
            .trim()
            .split_once('/')
            .ok_or_else(|| CoreError::Validation(format!("invalid repo_id: {repo_id}")))?;
        let api_url = format!(
            "{}/api/models/{}/{}?blobs=true",
            self.base_url,
            encode_uri_component(author),
            encode_uri_component(name)
        );
        let readme_url = format!(
            "{}/{}/{}/raw/main/README.md",
            self.base_url,
            encode_uri_component(author),
            encode_uri_component(name)
        );

        let (meta_res, readme_res) = tokio::join!(
            self.get_json::<RawHfModel>(&api_url),
            self.get_optional_text(&readme_url)
        );
        let raw_model = meta_res?;
        parse_model_details(raw_model, readme_res.as_deref(), hardware)
    }

    pub fn resolve_download_url(&self, repo_id: &str, filename: &str) -> Result<String, CoreError> {
        validate_repo_id(repo_id)?;
        validate_relative_filename(filename)?;
        let (author, name) = repo_id
            .trim()
            .split_once('/')
            .ok_or_else(|| CoreError::Validation(format!("invalid repo_id: {repo_id}")))?;
        let encoded_path = filename
            .split('/')
            .map(encode_uri_component)
            .collect::<Vec<_>>()
            .join("/");
        Ok(format!(
            "{}/{}/{}/resolve/main/{encoded_path}",
            self.base_url,
            encode_uri_component(author),
            encode_uri_component(name)
        ))
    }

    pub(crate) fn apply_auth(&self, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let builder = builder.header(USER_AGENT, YALI_USER_AGENT);
        if is_https_or_loopback_http(&self.base_url)
            && let Some(token) = self.hf_token()
        {
            builder.header(AUTHORIZATION, format!("Bearer {token}"))
        } else {
            builder
        }
    }

    async fn fetch_live_browse_feed(
        &self,
        sort: HubSortOrder,
        limit: u32,
    ) -> Result<Vec<RawHfModel>, CoreError> {
        let primary_limit = limit.clamp(16, 48);
        let secondary_limit = (limit / 2).clamp(8, 24);
        match sort {
            HubSortOrder::Trending => {
                let (trending_res, recent_res, downloads_res) = tokio::join!(
                    self.fetch_search_page(None, HubSortOrder::Trending, primary_limit),
                    self.fetch_search_page(None, HubSortOrder::RecentlyUpdated, secondary_limit),
                    self.fetch_search_page(None, HubSortOrder::MostDownloads, secondary_limit),
                );
                let mut combined = trending_res?;
                if let Ok(mut recent) = recent_res {
                    combined.append(&mut recent);
                }
                if let Ok(mut popular) = downloads_res {
                    combined.append(&mut popular);
                }
                Ok(combined)
            }
            other => {
                let (primary_res, trending_res) = tokio::join!(
                    self.fetch_search_page(None, other, primary_limit),
                    self.fetch_search_page(None, HubSortOrder::Trending, secondary_limit),
                );
                let mut combined = primary_res?;
                if let Ok(mut trending) = trending_res {
                    combined.append(&mut trending);
                }
                Ok(combined)
            }
        }
    }

    async fn fetch_staff_picks(
        &self,
        sort: HubSortOrder,
        limit: u32,
    ) -> Result<Vec<RawHfModel>, CoreError> {
        let per_query = (limit / 2).clamp(4, 25);
        let mut combined = Vec::new();
        for pick in &self.staff_pick_queries {
            let mut batch = self.fetch_search_page(Some(pick), sort, per_query).await?;
            combined.append(&mut batch);
        }
        Ok(combined)
    }

    async fn fetch_search_page(
        &self,
        search: Option<&str>,
        sort: HubSortOrder,
        limit: u32,
    ) -> Result<Vec<RawHfModel>, CoreError> {
        let sort_clause = match sort {
            HubSortOrder::Trending => "sort=trendingScore",
            HubSortOrder::MostDownloads => "sort=downloads&direction=-1",
            HubSortOrder::MostLikes => "sort=likes&direction=-1",
            HubSortOrder::RecentlyUpdated => "sort=lastModified&direction=-1",
        };
        let mut url = format!(
            "{}/api/models?filter=gguf&{sort_clause}&limit={limit}&full=true",
            self.base_url
        );
        if let Some(q) = search.filter(|s| !s.is_empty()) {
            url.push_str("&search=");
            url.push_str(&encode_uri_component(q));
        }
        self.get_json(&url).await
    }

    async fn get_json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T, CoreError> {
        let resp = self
            .apply_auth(self.http.get(url).timeout(self.request_timeout))
            .send()
            .await
            .map_err(HubError::from)?;
        decode_json_response(resp, url, true).await
    }

    async fn get_optional_text(&self, url: &str) -> Option<String> {
        let resp = self
            .apply_auth(self.http.get(url).timeout(self.request_timeout))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let bytes = read_bounded_bytes(resp, MAX_README_RESPONSE_BYTES)
            .await
            .ok()?;
        Some(match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
        })
    }
}

fn filter_raw_summaries(
    raw_items: &[RawHfModel],
    query: &HubSearchQuery,
    hardware: Option<&HardwareProfile>,
) -> Vec<HubModelSummary> {
    let mut seen = HashSet::new();
    let mut filtered = Vec::with_capacity(raw_items.len());
    for raw in raw_items {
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

fn sort_summaries(items: &mut [HubModelSummary], sort: HubSortOrder) {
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
