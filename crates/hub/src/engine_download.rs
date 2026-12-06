use std::fmt::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

use futures::StreamExt;
use reqwest::header::USER_AGENT;
use reqwest::redirect::Policy;
use sha2::{Digest, Sha256};
use tokio::fs::{File, OpenOptions};
use tokio::io::AsyncWriteExt;
use yali_core::{CoreError, is_valid_sha256_hex, validate_relative_filename};

use crate::engine_archive_fs::apply_no_follow_tokio;
use crate::engine_matcher::MatchedReleaseAsset;
use crate::error::HubError;
use crate::http::{
    ERROR_SNIPPET_CHARS, MAX_ERROR_RESPONSE_BYTES, YALI_USER_AGENT, read_truncated_error_bytes,
    truncate_snippet,
};

pub(crate) const MAX_ARCHIVE_DOWNLOAD_BYTES: u64 = 1536 * 1024 * 1024;
const MAX_REDIRECTS: usize = 10;

const ALLOWED_GITHUB_HOSTS: [&str; 4] = [
    "github.com",
    "api.github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

pub(crate) fn validate_github_origin_url(raw: &str) -> Result<(), CoreError> {
    let parsed = reqwest::Url::parse(raw.trim())
        .map_err(|err| CoreError::Validation(format!("invalid engine download URL: {err}")))?;
    if parsed.scheme() != "https" {
        return Err(CoreError::Validation(format!(
            "engine download URL must use https://: {raw}"
        )));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.port().is_some() {
        return Err(CoreError::Validation(format!(
            "engine download URL contains forbidden authority components: {raw}"
        )));
    }
    let Some(host) = parsed.host_str() else {
        return Err(CoreError::Validation(format!(
            "engine download URL is missing host: {raw}"
        )));
    };
    if !ALLOWED_GITHUB_HOSTS
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed))
    {
        return Err(CoreError::Validation(format!(
            "engine download host '{host}' is not on the GitHub allowlist"
        )));
    }
    Ok(())
}

pub(crate) fn validate_engine_url(raw: &str) -> Result<(), CoreError> {
    #[cfg(test)]
    if is_test_loopback_url(raw) {
        return Ok(());
    }
    validate_github_origin_url(raw)
}

#[cfg(test)]
fn is_test_loopback_url(raw: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(raw.trim()) else {
        return false;
    };
    matches!(parsed.scheme(), "http" | "https")
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
}

pub(crate) fn engine_redirect_policy() -> Policy {
    Policy::custom(|attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            return attempt.error("too many redirects while downloading engine archive");
        }
        if let Err(err) = validate_engine_url(attempt.url().as_str()) {
            return attempt.error(err.to_string());
        }
        attempt.follow()
    })
}

pub(crate) fn parse_expected_asset_sha256(
    digest: Option<&str>,
    asset_name: &str,
) -> Result<String, CoreError> {
    let raw = digest
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            CoreError::Validation(format!(
                "release asset {asset_name} is missing required sha256 digest"
            ))
        })?;
    let hex = raw
        .strip_prefix("sha256:")
        .or_else(|| raw.strip_prefix("SHA256:"))
        .ok_or_else(|| {
            CoreError::Validation(format!(
                "release asset {asset_name} digest must use 'sha256:' prefix"
            ))
        })?;
    let lower = hex.to_ascii_lowercase();
    if !is_valid_sha256_hex(&lower) {
        return Err(CoreError::Validation(format!(
            "release asset {asset_name} has invalid sha256 digest"
        )));
    }
    Ok(lower)
}

pub(crate) fn sanitize_release_tag(raw: &str) -> String {
    let filtered: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(48)
        .collect();
    let trimmed = filtered.trim_matches('.');
    if trimmed.is_empty() || trimmed.contains("..") {
        "latest".to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub(crate) fn sanitize_asset_filename(raw: &str) -> Result<&str, CoreError> {
    if raw.contains('/') {
        return Err(CoreError::Validation(format!(
            "release asset filename must not contain path separators: {raw}"
        )));
    }
    validate_relative_filename(raw)?;
    Ok(raw)
}

pub(crate) async fn download_and_verify_archive<F>(
    http: &reqwest::Client,
    matched: &MatchedReleaseAsset,
    dest_file: &Path,
    progress_interval: Duration,
    max_download_bytes: u64,
    mut on_progress: F,
) -> Result<(), CoreError>
where
    F: FnMut(u64, Option<u64>, u64),
{
    validate_engine_url(&matched.asset.browser_download_url)?;
    let expected_sha256 =
        parse_expected_asset_sha256(matched.asset.digest.as_deref(), &matched.asset.name)?;
    let (resp, total) = fetch_archive_response(http, matched, max_download_bytes).await?;

    let mut out = open_new_temp_archive(dest_file).await?;
    let stream_res = stream_and_hash_archive(
        resp,
        &mut out,
        total,
        progress_interval,
        max_download_bytes,
        &mut on_progress,
    )
    .await;
    // Close handle before unlinking on failure/mismatch so Windows does not reject remove_file.
    drop(out);
    let actual_sha256 = match stream_res {
        Ok(hex) => hex,
        Err(err) => {
            let _ = tokio::fs::remove_file(dest_file).await;
            return Err(err);
        }
    };
    if actual_sha256 != expected_sha256 {
        let _ = tokio::fs::remove_file(dest_file).await;
        return Err(HubError::IntegrityMismatch {
            filename: matched.asset.name.clone(),
            expected: expected_sha256,
            actual: actual_sha256,
        }
        .into());
    }
    Ok(())
}

async fn fetch_archive_response(
    http: &reqwest::Client,
    matched: &MatchedReleaseAsset,
    max_download_bytes: u64,
) -> Result<(reqwest::Response, Option<u64>), CoreError> {
    if matched.asset.size > max_download_bytes {
        return Err(CoreError::Download(format!(
            "engine archive {} exceeds {} byte download limit",
            matched.asset.name, max_download_bytes
        )));
    }
    let resp = http
        .get(&matched.asset.browser_download_url)
        .header(USER_AGENT, YALI_USER_AGENT)
        .send()
        .await
        .map_err(HubError::from)?;
    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let bytes = read_truncated_error_bytes(resp, MAX_ERROR_RESPONSE_BYTES).await;
        return Err(HubError::HttpStatus {
            status,
            endpoint: matched.asset.browser_download_url.clone(),
            message: truncate_snippet(&bytes, ERROR_SNIPPET_CHARS),
        }
        .into());
    }
    let total = resp
        .content_length()
        .or((matched.asset.size > 0).then_some(matched.asset.size));
    if total.is_some_and(|len| len > max_download_bytes) {
        return Err(CoreError::Download(format!(
            "engine archive {} exceeds {} byte download limit",
            matched.asset.name, max_download_bytes
        )));
    }
    Ok((resp, total))
}

async fn open_new_temp_archive(path: &Path) -> Result<File, CoreError> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    apply_no_follow_tokio(&mut opts);
    opts.open(path)
        .await
        .map_err(|err| HubError::Io(err).into())
}

async fn stream_and_hash_archive<F>(
    resp: reqwest::Response,
    out: &mut File,
    total: Option<u64>,
    progress_interval: Duration,
    max_download_bytes: u64,
    on_progress: &mut F,
) -> Result<String, CoreError>
where
    F: FnMut(u64, Option<u64>, u64),
{
    let mut stream = resp.bytes_stream();
    let mut hasher = Sha256::new();
    let mut downloaded = 0_u64;
    let mut last_emit = Instant::now();
    let mut last_bytes = 0_u64;

    on_progress(0, total, 0);
    while let Some(chunk_res) = stream.next().await {
        let bytes = chunk_res.map_err(HubError::Http)?;
        let next = downloaded.saturating_add(u64::try_from(bytes.len()).unwrap_or(0));
        if next > max_download_bytes {
            return Err(CoreError::Download(format!(
                "engine archive stream exceeded {max_download_bytes} byte download limit"
            )));
        }
        hasher.update(&bytes);
        out.write_all(&bytes).await.map_err(HubError::Io)?;
        downloaded = next;

        let elapsed = last_emit.elapsed();
        if elapsed >= progress_interval {
            let delta = downloaded.saturating_sub(last_bytes);
            let bps = ((delta as f64) / elapsed.as_secs_f64().max(1e-6)).round() as u64;
            on_progress(downloaded, total, bps);
            last_emit = Instant::now();
            last_bytes = downloaded;
        }
    }
    out.flush().await.map_err(HubError::Io)?;
    on_progress(downloaded, total, 0);

    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(hex)
}
