use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use tokio::process::Command;
use yali_core::TargetOs;

pub(crate) const SCRUBBED_CHILD_ENV_VARS: &[&str] = &[
    "HF_TOKEN",
    "HUGGING_FACE_HUB_TOKEN",
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "GITHUB_TOKEN",
    "GH_TOKEN",
    "SSH_AUTH_SOCK",
];

pub fn resolve_llama_server_binary(configured: &Path) -> Option<PathBuf> {
    let path_env = std::env::var_os("PATH");
    resolve_binary_in_path(configured, path_env.as_deref())
}

pub async fn resolve_llama_server_binary_async(configured: PathBuf) -> Option<PathBuf> {
    tokio::task::spawn_blocking(move || resolve_llama_server_binary(&configured))
        .await
        .ok()
        .flatten()
}

pub(crate) fn scrub_sensitive_env(cmd: &mut Command) {
    for key in SCRUBBED_CHILD_ENV_VARS {
        cmd.env_remove(key);
    }
}

pub(crate) fn resolve_binary_in_path(
    configured: &Path,
    path_env: Option<&OsStr>,
) -> Option<PathBuf> {
    let raw = configured.to_str().map(str::trim);
    let candidate = match raw {
        Some("") => return None,
        Some(trimmed) => Path::new(trimmed),
        None => configured,
    };
    if candidate.is_absolute() || candidate.components().count() > 1 {
        return is_executable_file(candidate).then(|| candidate.to_path_buf());
    }
    let path_var = path_env?;
    for dir in std::env::split_paths(path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let direct = dir.join(candidate);
        if is_executable_file(&direct) {
            return Some(direct);
        }
        #[cfg(target_os = "windows")]
        if candidate.extension().is_none()
            && let Some(name) = candidate.to_str()
        {
            let with_exe = dir.join(format!("{name}.exe"));
            if is_executable_file(&with_exe) {
                return Some(with_exe);
            }
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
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

    // AppImage sets `LD_LIBRARY_PATH=$APPDIR/usr/lib:...` with older GUI runtime libs; keep
    // `bin_dir` first and drop `$APPDIR` segments when spawning an external `llama-server`.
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

pub(crate) fn resolve_companion_library_env(
    binary_path: &Path,
) -> Option<(&'static str, OsString)> {
    let os = TargetOs::current();
    let env_key = companion_library_env_key(os);
    let existing = std::env::var_os(env_key);
    let appdir = (os == TargetOs::Linux)
        .then(|| std::env::var_os("APPDIR"))
        .flatten();
    build_companion_library_search_path(binary_path, existing.as_deref(), appdir.as_deref())
        .map(|joined| (env_key, joined))
}

pub(crate) async fn resolve_companion_library_env_async(
    binary_path: PathBuf,
) -> Option<(&'static str, OsString)> {
    tokio::task::spawn_blocking(move || resolve_companion_library_env(&binary_path))
        .await
        .ok()
        .flatten()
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
    // SAFETY: `geteuid` is an infallible POSIX syscall with no preconditions.
    #[allow(unsafe_code)]
    let euid = unsafe { libc::geteuid() };
    meta.uid() == euid
}

#[cfg(not(unix))]
fn is_trusted_library_dir(dir: &Path) -> bool {
    dir.is_dir()
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn resolves_direct_executable_and_path_lookup_and_rejects_missing() -> Result<(), Box<dyn Error>>
    {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let root =
            std::env::temp_dir().join(format!("yali-resolve-bin-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&root)?;

        let bin_path = root.join("llama-server");
        std::fs::write(&bin_path, b"#!/bin/sh\nexit 0\n")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin_path, std::fs::Permissions::from_mode(0o644))?;
            assert_eq!(resolve_binary_in_path(&bin_path, None), None);
            std::fs::set_permissions(&bin_path, std::fs::Permissions::from_mode(0o755))?;
        }

        assert_eq!(
            resolve_binary_in_path(&bin_path, None),
            Some(bin_path.clone())
        );
        assert_eq!(
            resolve_binary_in_path(Path::new("llama-server"), Some(root.as_os_str())),
            Some(bin_path)
        );
        assert_eq!(
            resolve_binary_in_path(Path::new("llama-server"), Some(OsStr::new(""))),
            None
        );
        assert_eq!(resolve_binary_in_path(Path::new(""), None), None);
        assert_eq!(
            resolve_binary_in_path(&root.join("missing-bin"), None),
            None
        );

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn prepends_trusted_companion_dirs_and_rejects_group_world_writable()
    -> Result<(), Box<dyn Error>> {
        assert_eq!(
            companion_library_env_key(TargetOs::Linux),
            "LD_LIBRARY_PATH"
        );
        assert_eq!(companion_library_env_key(TargetOs::Windows), "PATH");
        assert_eq!(
            companion_library_env_key(TargetOs::MacOs),
            "DYLD_LIBRARY_PATH"
        );

        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let root =
            std::env::temp_dir().join(format!("yali-lib-env-{}-{stamp}", std::process::id()));
        let bin_dir = root.join("bin");
        let lib_dir = root.join("lib");
        let appdir = root.join("mount_YaliAppImage");
        let appdir_lib = appdir.join("usr/lib");
        let cuda_lib = root.join("cuda/lib64");
        std::fs::create_dir_all(&bin_dir)?;
        std::fs::create_dir_all(&lib_dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin_dir, std::fs::Permissions::from_mode(0o755))?;
            std::fs::set_permissions(&lib_dir, std::fs::Permissions::from_mode(0o755))?;
        }

        let existing = std::env::join_paths([&appdir_lib, &cuda_lib])?;
        let search = build_companion_library_search_path(
            &bin_dir.join("llama-server"),
            Some(&existing),
            Some(appdir.as_os_str()),
        )
        .ok_or("expected search path")?;
        let parts: Vec<PathBuf> = std::env::split_paths(&search).collect();
        assert_eq!(
            parts,
            vec![bin_dir.clone(), lib_dir.clone(), cuda_lib.clone()]
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin_dir, std::fs::Permissions::from_mode(0o775))?;
            std::fs::set_permissions(&lib_dir, std::fs::Permissions::from_mode(0o777))?;
            let untrusted = build_companion_library_search_path(
                &bin_dir.join("llama-server"),
                Some(&existing),
                Some(appdir.as_os_str()),
            )
            .ok_or("expected fallback search path")?;
            let untrusted_parts: Vec<PathBuf> = std::env::split_paths(&untrusted).collect();
            assert_eq!(untrusted_parts, vec![cuda_lib]);
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }
}
