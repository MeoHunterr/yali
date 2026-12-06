use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::Command;
use yali_core::{BackendKind, CoreError, EngineBackend, HardwareProfile, TargetOs};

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

pub async fn verify_llama_server_binary(
    binary_path: &Path,
    timeout: Duration,
) -> Result<String, CoreError> {
    let mut cmd = Command::new(binary_path);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    apply_companion_library_env(&mut cmd, binary_path);

    let output = tokio::time::timeout(timeout, cmd.output())
        .await
        .map_err(|_| {
            CoreError::Timeout(format!(
                "llama-server --version timed out: {}",
                binary_path.display()
            ))
        })?
        .map_err(|err| CoreError::Backend {
            kind: BackendKind::LlamaServerLocal,
            message: format!("failed to execute {}: {err}", binary_path.display()),
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(CoreError::Backend {
            kind: BackendKind::LlamaServerLocal,
            message: format!(
                "llama-server --version failed ({}): {stderr}",
                output.status
            ),
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let first_line = stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("llama-server verified")
        .to_owned();
    Ok(first_line)
}

pub(crate) const fn companion_library_env_key(os: TargetOs) -> &'static str {
    match os {
        TargetOs::Windows => "PATH",
        TargetOs::MacOs => "DYLD_LIBRARY_PATH",
        TargetOs::Linux => "LD_LIBRARY_PATH",
    }
}

pub(crate) fn build_companion_library_search_path(
    binary_path: &Path,
    existing: Option<&OsStr>,
    appdir: Option<&OsStr>,
) -> Option<OsString> {
    let raw_parent = binary_path.parent().filter(|p| !p.as_os_str().is_empty())?;
    let bin_dir = if raw_parent.is_absolute() {
        raw_parent.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(raw_parent))
            .unwrap_or_else(|_| raw_parent.to_path_buf())
    };

    let mut dirs: Vec<PathBuf> = vec![bin_dir.clone()];
    if let Ok(canon) = std::fs::canonicalize(binary_path)
        && let Some(canon_parent) = canon.parent()
        && canon_parent != bin_dir
    {
        dirs.push(canon_parent.to_path_buf());
    }
    if let Some(sibling_lib) = bin_dir.parent().map(|p| p.join("lib"))
        && sibling_lib.is_dir()
        && !dirs.contains(&sibling_lib)
    {
        dirs.push(sibling_lib);
    }

    // Inside Linux AppImages, `$APPDIR/usr/lib` injects older `libstdc++`/`libvulkan` into
    // `LD_LIBRARY_PATH`; keep companion `bin_dir` first and drop `$APPDIR` entries for external binaries.
    let strip_appdir = appdir
        .map(Path::new)
        .filter(|ad| !ad.as_os_str().is_empty() && !bin_dir.starts_with(ad));

    if let Some(raw_existing) = existing {
        for entry in std::env::split_paths(raw_existing) {
            if entry.as_os_str().is_empty() || dirs.contains(&entry) {
                continue;
            }
            if strip_appdir.is_some_and(|ad| entry.starts_with(ad)) {
                continue;
            }
            dirs.push(entry);
        }
    }
    std::env::join_paths(dirs).ok()
}

fn apply_companion_library_env(cmd: &mut Command, binary_path: &Path) {
    let os = TargetOs::current();
    let env_key = companion_library_env_key(os);
    let existing = std::env::var_os(env_key);
    let appdir = (os == TargetOs::Linux)
        .then(|| std::env::var_os("APPDIR"))
        .flatten();
    if let Some(joined) =
        build_companion_library_search_path(binary_path, existing.as_deref(), appdir.as_deref())
    {
        cmd.env(env_key, joined);
    }
}
