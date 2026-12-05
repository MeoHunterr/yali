use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use tokio::process::Command;

pub fn resolve_llama_server_binary(configured: &Path) -> Option<PathBuf> {
    let path_env = std::env::var_os("PATH");
    resolve_binary_in_path(configured, path_env.as_deref())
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
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub(crate) fn apply_companion_library_env(cmd: &mut Command, binary_path: &Path) {
    let Some(bin_dir) = binary_path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return;
    };
    // Prepend binary directory (and sibling `../lib` when present) so companion `libllama`/`libggml`
    // shared libraries load cleanly even when an archive build omits `$ORIGIN` in `DT_RUNPATH`.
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
}
