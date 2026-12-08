use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;
use yali_core::{BackendKind, CoreError, TargetOs};

const SCRUBBED_CHILD_ENV_VARS: &[&str] = &[
    "HF_TOKEN",
    "HUGGING_FACE_HUB_TOKEN",
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "GITHUB_TOKEN",
    "GH_TOKEN",
    "SSH_AUTH_SOCK",
    "LLAMA_API_KEY",
];

pub async fn verify_llama_server_binary(
    binary_path: &Path,
    timeout: Duration,
) -> Result<String, CoreError> {
    let bin_for_env = binary_path.to_path_buf();
    let lib_env = tokio::task::spawn_blocking(move || resolve_companion_library_env(&bin_for_env))
        .await
        .ok()
        .flatten();
    let mut cmd = Command::new(binary_path);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    for key in SCRUBBED_CHILD_ENV_VARS {
        cmd.env_remove(key);
    }
    if let Some((env_key, joined)) = lib_env {
        cmd.env(env_key, joined);
    }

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

    let mut dirs: Vec<PathBuf> = Vec::new();
    if is_trusted_library_dir(&bin_dir) {
        dirs.push(bin_dir.clone());
    }
    if let Ok(canon) = std::fs::canonicalize(binary_path)
        && let Some(canon_parent) = canon.parent()
        && is_trusted_library_dir(canon_parent)
        && !dirs.contains(&canon_parent.to_path_buf())
    {
        dirs.push(canon_parent.to_path_buf());
    }
    if let Some(sibling_lib) = bin_dir.parent().map(|p| p.join("lib"))
        && is_trusted_library_dir(&sibling_lib)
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
    if dirs.is_empty() {
        return None;
    }
    std::env::join_paths(dirs).ok()
}

fn resolve_companion_library_env(binary_path: &Path) -> Option<(&'static str, OsString)> {
    let os = TargetOs::current();
    let env_key = companion_library_env_key(os);
    let existing = std::env::var_os(env_key);
    let appdir = (os == TargetOs::Linux)
        .then(|| std::env::var_os("APPDIR"))
        .flatten();
    build_companion_library_search_path(binary_path, existing.as_deref(), appdir.as_deref())
        .map(|joined| (env_key, joined))
}

#[cfg(unix)]
fn is_trusted_library_dir(dir: &Path) -> bool {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let Ok(meta) = std::fs::metadata(dir) else {
        return false;
    };
    if !meta.is_dir() || (meta.permissions().mode() & 0o022 != 0) {
        return false;
    }
    current_unix_uid().is_some_and(|uid| meta.uid() == uid)
}

#[cfg(unix)]
fn current_unix_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    use std::sync::OnceLock;

    static CACHED_UID: OnceLock<Option<u32>> = OnceLock::new();
    *CACHED_UID.get_or_init(|| {
        if let Ok(meta) = std::fs::metadata("/proc/self") {
            return Some(meta.uid());
        }
        let output = std::process::Command::new("id")
            .arg("-u")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8(output.stdout).ok())
            .flatten()
            .and_then(|s| s.trim().parse::<u32>().ok())
    })
}

#[cfg(not(unix))]
fn is_trusted_library_dir(dir: &Path) -> bool {
    dir.is_dir()
}
