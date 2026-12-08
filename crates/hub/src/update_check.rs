use std::time::Duration;

use serde::Deserialize;
use yali_core::CoreError;

use crate::http::{DEFAULT_CONNECT_TIMEOUT, build_http_client, decode_json_response};

pub const YALI_RELEASES_LATEST_URL: &str =
    "https://api.github.com/repos/MeoHunterr/yali/releases/latest";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppUpdateCheck {
    pub current_version: String,
    pub latest_version: String,
    pub release_url: String,
    pub update_available: bool,
}

#[derive(Debug, Deserialize)]
struct RawGithubLatest {
    tag_name: String,
    #[serde(default)]
    html_url: String,
}

pub async fn check_latest_app_release(current_version: &str) -> Result<AppUpdateCheck, CoreError> {
    check_latest_app_release_at(YALI_RELEASES_LATEST_URL, current_version).await
}

pub async fn check_latest_app_release_at(
    endpoint: &str,
    current_version: &str,
) -> Result<AppUpdateCheck, CoreError> {
    if !endpoint.starts_with("https://api.github.com/")
        && !endpoint.starts_with("http://127.0.0.1:")
        && !endpoint.starts_with("http://localhost:")
    {
        return Err(CoreError::Validation(
            "update check endpoint must target api.github.com over HTTPS".to_owned(),
        ));
    }
    let client = build_http_client(DEFAULT_CONNECT_TIMEOUT, Duration::from_secs(10))?;
    let resp = client
        .get(endpoint)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(crate::error::HubError::from)?;
    let raw: RawGithubLatest = decode_json_response(resp, endpoint, false).await?;
    let latest_clean = raw
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_owned();
    let current_clean = current_version
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_owned();
    let update_available = is_newer_semver(&current_clean, &latest_clean);
    let release_url = if raw
        .html_url
        .starts_with("https://github.com/MeoHunterr/yali/")
        && !raw.html_url.chars().any(char::is_control)
    {
        raw.html_url
    } else {
        "https://github.com/MeoHunterr/yali/releases".to_owned()
    };
    Ok(AppUpdateCheck {
        current_version: current_clean,
        latest_version: latest_clean,
        release_url,
        update_available,
    })
}

pub fn is_newer_semver(current: &str, candidate: &str) -> bool {
    let parse = |s: &str| -> Option<(u64, u64, u64)> {
        let base = s.split(['-', '+']).next()?;
        let mut parts = base.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next().unwrap_or("0").parse().ok()?;
        Some((major, minor, patch))
    };
    match (parse(current), parse(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}
