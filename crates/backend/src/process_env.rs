use std::path::Path;

use tokio::process::Command;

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
