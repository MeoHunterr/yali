use serde::{Deserialize, Serialize};
use yali_core::{CoreError, EngineBackend, HardwareProfile, TargetOs};

pub use crate::engine_runtime_env::verify_llama_server_binary;
#[cfg(test)]
pub(crate) use crate::engine_runtime_env::{
    build_companion_library_search_path, companion_library_env_key,
};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GithubRelease {
    pub tag_name: String,
    pub draft: bool,
    pub assets: Vec<GithubReleaseAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GithubReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
    pub digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchedReleaseAsset {
    pub asset: GithubReleaseAsset,
    pub resolved_backend: EngineBackend,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum ReleaseApiPayload {
    Single(GithubRelease),
    List(Vec<GithubRelease>),
}

pub(crate) fn derive_releases_list_url(releases_url: &str) -> Option<String> {
    releases_url
        .trim()
        .trim_end_matches('/')
        .strip_suffix("/releases/latest")
        .map(|prefix| format!("{prefix}/releases?per_page=5"))
}

pub(crate) fn merge_release_candidates(
    latest: GithubRelease,
    recent: Vec<GithubRelease>,
) -> Vec<GithubRelease> {
    let mut combined = Vec::with_capacity(recent.len() + 1);
    if !latest.draft {
        combined.push(latest);
    }
    for rel in recent {
        if !combined.iter().any(|c| c.tag_name == rel.tag_name) {
            combined.push(rel);
        }
    }
    combined
}

pub fn select_release_asset(
    releases: &[GithubRelease],
    os: TargetOs,
    hardware: Option<&HardwareProfile>,
    preferred: Option<EngineBackend>,
) -> Result<(GithubRelease, MatchedReleaseAsset), CoreError> {
    let candidates = EngineBackend::candidate_order(hardware, preferred);
    for backend in candidates {
        for release in releases {
            if release.draft || release.assets.is_empty() {
                continue;
            }
            if let Some(matched) = match_single_backend(&release.assets, os, backend) {
                return Ok((release.clone(), matched));
            }
        }
    }
    Err(not_found_asset_error(os, preferred))
}

pub fn match_release_asset(
    assets: &[GithubReleaseAsset],
    os: TargetOs,
    hardware: Option<&HardwareProfile>,
    preferred: Option<EngineBackend>,
) -> Result<MatchedReleaseAsset, CoreError> {
    let candidates = EngineBackend::candidate_order(hardware, preferred);
    for backend in candidates {
        if let Some(matched) = match_single_backend(assets, os, backend) {
            return Ok(matched);
        }
    }
    Err(not_found_asset_error(os, preferred))
}

pub(crate) fn match_single_backend(
    assets: &[GithubReleaseAsset],
    os: TargetOs,
    backend: EngineBackend,
) -> Option<MatchedReleaseAsset> {
    assets
        .iter()
        .filter(|a| is_candidate_binary_archive(&a.name, os))
        .filter_map(|a| score_asset_for_backend(&a.name, os, backend).map(|score| (score, a)))
        .max_by(|(s1, a1), (s2, a2)| s1.cmp(s2).then_with(|| a1.name.cmp(&a2.name)))
        .map(|(_, chosen)| MatchedReleaseAsset {
            asset: chosen.clone(),
            resolved_backend: backend,
        })
}

fn not_found_asset_error(os: TargetOs, preferred: Option<EngineBackend>) -> CoreError {
    CoreError::NotFound {
        entity: "engine_release_asset".to_owned(),
        id: format!(
            "{os}/{}",
            preferred.map_or_else(|| "auto".to_owned(), |b| b.to_string())
        ),
    }
}

fn is_candidate_binary_archive(name: &str, os: TargetOs) -> bool {
    let lower = name.to_ascii_lowercase();
    let valid_ext =
        lower.ends_with(".tar.gz") || lower.ends_with(".tgz") || lower.ends_with(".zip");
    if !valid_ext
        || lower.starts_with("cudart-")
        || lower.contains("cudart-llama")
        || lower.contains("xcframework")
    {
        return false;
    }

    match os {
        TargetOs::Linux => {
            (lower.contains("ubuntu") || lower.contains("linux"))
                && (lower.contains("x64") || lower.contains("x86_64"))
                && !lower.contains("arm64")
                && !lower.contains("aarch64")
                && !lower.contains("s390x")
                && !lower.contains("ppc64")
                && !lower.contains("openeuler")
                && !lower.contains("macos")
                && !lower.contains("darwin")
                && !lower.contains("win")
        }
        TargetOs::Windows => {
            lower.contains("win")
                && !lower.contains("darwin")
                && !lower.contains("macos")
                && !lower.contains("ubuntu")
                && !lower.contains("linux")
                && (lower.contains("x64") || lower.contains("x86_64"))
                && !lower.contains("arm64")
                && !lower.contains("aarch64")
        }
        TargetOs::MacOs => {
            (lower.contains("macos") || lower.contains("darwin"))
                && (lower.contains("arm64")
                    || lower.contains("aarch64")
                    || lower.contains("x64")
                    || lower.contains("x86_64"))
        }
    }
}

fn score_asset_for_backend(name: &str, os: TargetOs, backend: EngineBackend) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    let is_tar = lower.ends_with(".tar.gz") || lower.ends_with(".tgz");
    let ext_bonus = if (os == TargetOs::Windows && lower.ends_with(".zip"))
        || (os != TargetOs::Windows && is_tar)
    {
        2
    } else {
        1
    };

    match backend {
        EngineBackend::Vulkan => lower.contains("vulkan").then_some(100 + ext_bonus),
        EngineBackend::Cuda if lower.contains("cuda") => {
            let cu_bonus = if lower.contains("12.") || lower.contains("cu12") {
                20
            } else {
                10
            };
            Some(100 + cu_bonus + ext_bonus)
        }
        EngineBackend::Cuda => None,
        EngineBackend::Cpu => score_cpu_asset(&lower, os).map(|s| s + ext_bonus),
    }
}

fn score_cpu_asset(lower: &str, os: TargetOs) -> Option<u32> {
    const EXCLUDED: [&str; 11] = [
        "vulkan", "cuda", "rocm", "hip", "sycl", "opencl", "kompute", "metal", "cann", "musa",
        "avx512",
    ];
    if EXCLUDED.iter().any(|tag| lower.contains(tag)) {
        return None;
    }
    let isa = if lower.contains("avx2") {
        40
    } else if lower.contains("cpu") {
        35
    } else if !lower.contains("noavx") && !lower.contains("-avx-") {
        25
    } else if lower.contains("-avx-") {
        15
    } else {
        10
    };
    let arch_bonus =
        if os == TargetOs::MacOs && (lower.contains("arm64") || lower.contains("aarch64")) {
            5
        } else {
            0
        };
    Some(isa + arch_bonus)
}
