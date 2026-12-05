use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::Command;
use yali_core::{BackendKind, CoreError, EngineBackend, HardwareProfile, TargetOs};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GithubRelease {
    pub tag_name: String,
    pub assets: Vec<GithubReleaseAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GithubReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchedReleaseAsset {
    pub asset: GithubReleaseAsset,
    pub resolved_backend: EngineBackend,
}

pub fn match_release_asset(
    assets: &[GithubReleaseAsset],
    os: TargetOs,
    hardware: Option<&HardwareProfile>,
    preferred: Option<EngineBackend>,
) -> Result<MatchedReleaseAsset, CoreError> {
    let candidates = EngineBackend::candidate_order(hardware, preferred);
    for backend in candidates {
        let best = assets
            .iter()
            .filter(|a| is_candidate_binary_archive(&a.name, os))
            .filter_map(|a| score_asset_for_backend(&a.name, backend).map(|score| (score, a)))
            .max_by(|(s1, a1), (s2, a2)| s1.cmp(s2).then_with(|| a1.name.cmp(&a2.name)));
        if let Some((_, chosen)) = best {
            return Ok(MatchedReleaseAsset {
                asset: chosen.clone(),
                resolved_backend: backend,
            });
        }
    }
    Err(CoreError::NotFound {
        entity: "engine_release_asset".to_owned(),
        id: format!(
            "{os}/{}",
            preferred.map_or_else(|| "auto".to_owned(), |b| b.to_string())
        ),
    })
}

fn is_candidate_binary_archive(name: &str, os: TargetOs) -> bool {
    let lower = name.to_ascii_lowercase();
    let valid_ext =
        lower.ends_with(".tar.gz") || lower.ends_with(".tgz") || lower.ends_with(".zip");
    if !valid_ext || !lower.starts_with("llama-") || !lower.contains("-bin-") {
        return false;
    }
    let os_ok = match os {
        TargetOs::Linux => lower.contains("ubuntu") || lower.contains("linux"),
        TargetOs::Windows => lower.contains("win-") || lower.contains("windows"),
        TargetOs::MacOs => lower.contains("macos"),
    };
    if !os_ok {
        return false;
    }
    match os {
        TargetOs::Linux | TargetOs::Windows => {
            (lower.contains("x64") || lower.contains("x86_64"))
                && !lower.contains("arm64")
                && !lower.contains("aarch64")
                && !lower.contains("s390x")
                && !lower.contains("ppc64")
        }
        TargetOs::MacOs => lower.contains("arm64") || lower.contains("x64"),
    }
}

fn score_asset_for_backend(name: &str, backend: EngineBackend) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    match backend {
        EngineBackend::Vulkan => lower.contains("vulkan").then_some(100),
        EngineBackend::Cuda => {
            if !lower.contains("cuda") {
                return None;
            }
            let bonus = if lower.contains("12.") || lower.contains("cu12") {
                20
            } else {
                10
            };
            Some(100 + bonus)
        }
        EngineBackend::Cpu => {
            let gpu_tags = [
                "vulkan", "cuda", "rocm", "hip", "sycl", "opencl", "kompute", "metal", "cann",
                "musa", "avx512",
            ];
            if gpu_tags.iter().any(|tag| lower.contains(tag)) {
                return None;
            }
            if lower.contains("avx2") {
                Some(40)
            } else if lower.contains("-cpu-") {
                Some(30)
            } else if !lower.contains("noavx") && !lower.contains("-avx-") {
                Some(20)
            } else {
                Some(10)
            }
        }
    }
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

fn apply_companion_library_env(cmd: &mut Command, binary_path: &Path) {
    let Some(bin_dir) = binary_path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return;
    };
    // Prepend extracted directory (and sibling `../lib` when CMake split-layout is used) so companion
    // `libllama`/`libggml` shared objects resolve even if upstream omitted `$ORIGIN` in `DT_RUNPATH`.
    let env_key = if cfg!(target_os = "windows") {
        "PATH"
    } else if cfg!(target_os = "macos") {
        "DYLD_LIBRARY_PATH"
    } else {
        "LD_LIBRARY_PATH"
    };
    let mut paths = vec![bin_dir.to_path_buf()];
    if let Some(sibling_lib) = bin_dir.parent().map(|p| p.join("lib"))
        && sibling_lib.is_dir()
    {
        paths.push(sibling_lib);
    }
    if let Some(existing) = std::env::var_os(env_key) {
        paths.extend(std::env::split_paths(&existing));
    }
    if let Ok(joined) = std::env::join_paths(paths) {
        cmd.env(env_key, joined);
    }
}
