use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::app_icon::{APP_ID, BRAND_MARK_SVG, encode_png};

const PNG_SIZES: [u32; 5] = [32, 48, 64, 128, 256];
static TMP_WRITE_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn ensure_xdg_integration() {
    let Some(data_home) = resolve_data_home() else {
        return;
    };
    let Some(exec_path) = resolve_exec_path() else {
        return;
    };
    if let Ok(true) = ensure_xdg_integration_in(&data_home, &exec_path) {
        let hicolor_dir = data_home.join("icons").join("hicolor");
        let apps_dir = data_home.join("applications");
        touch_directory(&hicolor_dir);
        refresh_desktop_caches(&apps_dir);
    }
}

pub(crate) fn ensure_xdg_integration_in(data_home: &Path, exec_path: &str) -> io::Result<bool> {
    let hicolor_dir = data_home.join("icons").join("hicolor");
    let mut changed = remove_shadowing_hicolor_index(&hicolor_dir);

    let mut png_256 = Vec::new();
    for size in PNG_SIZES {
        let png = encode_png(size);
        let icon_path = hicolor_dir
            .join(format!("{size}x{size}"))
            .join("apps")
            .join(format!("{APP_ID}.png"));
        if write_if_changed(&icon_path, &png)? {
            changed = true;
        }
        if size == 256 {
            png_256 = png;
        }
    }

    let pixmap_path = data_home.join("pixmaps").join(format!("{APP_ID}.png"));
    if write_if_changed(&pixmap_path, &png_256)? {
        changed = true;
    }

    let yali_data_dir = data_home.join("yali");
    ensure_private_yali_dir(&yali_data_dir)?;
    let canonical_icon_path = yali_data_dir.join("yali-icon-256.png");
    if write_if_changed(&canonical_icon_path, &png_256)? {
        changed = true;
    }

    let svg_path = hicolor_dir
        .join("scalable")
        .join("apps")
        .join(format!("{APP_ID}.svg"));
    if write_if_changed(&svg_path, BRAND_MARK_SVG.as_bytes())? {
        changed = true;
    }

    let desktop_path = data_home
        .join("applications")
        .join(format!("{APP_ID}.desktop"));
    let icon_entry = canonical_icon_path.to_str().unwrap_or(APP_ID);
    let desktop_entry = render_desktop_entry(exec_path, icon_entry)?;
    if write_if_changed(&desktop_path, desktop_entry.as_bytes())? {
        changed = true;
    }

    Ok(changed)
}

fn remove_shadowing_hicolor_index(hicolor_dir: &Path) -> bool {
    let mut removed = false;
    for filename in ["index.theme", "icon-theme.cache"] {
        let candidate = hicolor_dir.join(filename);
        if candidate.exists() && fs::remove_file(&candidate).is_ok() {
            removed = true;
        }
    }
    removed
}

fn resolve_data_home() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        return Some(PathBuf::from(xdg));
    }
    let home = std::env::var("HOME").ok()?;
    if home.trim().is_empty() {
        return None;
    }
    Some(Path::new(&home).join(".local").join("share"))
}

fn resolve_exec_path() -> Option<String> {
    if let Ok(appimage) = std::env::var("APPIMAGE")
        && !appimage.trim().is_empty()
    {
        return Some(appimage);
    }
    let exe = std::env::current_exe().ok()?;
    exe.to_str().map(str::to_owned)
}

fn ensure_private_yali_dir(dir: &Path) -> io::Result<()> {
    if let Ok(meta) = fs::symlink_metadata(dir)
        && meta.file_type().is_symlink()
    {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("refusing to use symlink data directory {}", dir.display()),
        ));
    }
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let handle = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)?;
    handle.set_permissions(fs::Permissions::from_mode(0o700))
}

pub(crate) fn write_if_changed(path: &Path, content: &[u8]) -> io::Result<bool> {
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(
            ErrorKind::InvalidInput,
            "target path has no parent directory",
        )
    })?;
    fs::create_dir_all(parent)?;
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                format!("refusing to write through symlink {}", path.display()),
            ));
        }
        if read_nofollow(path).ok().as_deref() == Some(content) {
            return Ok(false);
        }
    }
    let seq = TMP_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".yali-xdg-{}-{seq}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o644)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&tmp)?;
    if let Err(err) = file.write_all(content).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    drop(file);
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(true)
}

fn read_nofollow(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;
    Ok(buf)
}

fn render_desktop_entry(exec_path: &str, icon_value: &str) -> io::Result<String> {
    if contains_control_chars(exec_path) || contains_control_chars(icon_value) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "desktop entry paths must not contain CR/LF or control characters",
        ));
    }
    let exec_value = escape_desktop_exec_arg(exec_path);
    Ok(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Yali\n\
         GenericName=Local AI Studio\n\
         Comment=Pure Rust, native, GPU-rendered Local AI Studio\n\
         Exec={exec_value} %f\n\
         Icon={icon_value}\n\
         Terminal=false\n\
         Categories=Development;Utility;\n\
         Keywords=AI;LLM;GGUF;Ollama;Inference;Chat;Local;\n\
         StartupNotify=true\n\
         StartupWMClass={APP_ID}\n"
    ))
}

fn contains_control_chars(value: &str) -> bool {
    value.chars().any(char::is_control)
}

fn escape_desktop_exec_arg(exec_path: &str) -> String {
    let needs_quoting = exec_path.chars().any(|ch| {
        matches!(
            ch,
            ' ' | '\t'
                | '"'
                | '\\'
                | '$'
                | '`'
                | '\''
                | '>'
                | '<'
                | '~'
                | '|'
                | '&'
                | ';'
                | '*'
                | '?'
                | '#'
                | '('
                | ')'
                | '='
        )
    });
    if !needs_quoting {
        return exec_path.replace('%', "%%");
    }
    let mut escaped = String::with_capacity(exec_path.len() + 8);
    escaped.push('"');
    for ch in exec_path.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '$' => escaped.push_str("\\$"),
            '`' => escaped.push_str("\\`"),
            '%' => escaped.push_str("%%"),
            other => escaped.push(other),
        }
    }
    escaped.push('"');
    escaped
}

fn touch_directory(dir: &Path) {
    let seq = TMP_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let probe = dir.join(format!(
        ".yali-icon-cache-stamp-{}-{seq}",
        std::process::id()
    ));
    let opened = OpenOptions::new()
        .create_new(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&probe);
    if opened.is_ok() {
        drop(opened);
        let _ = fs::remove_file(&probe);
    }
}

pub(crate) fn resolve_cache_home_with(get_env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(xdg_cache) = get_env("XDG_CACHE_HOME") {
        let trimmed = xdg_cache.trim();
        if !trimmed.is_empty() && Path::new(trimmed).is_absolute() {
            return Some(PathBuf::from(trimmed));
        }
    }
    let home = get_env("HOME")?;
    let trimmed = home.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(Path::new(trimmed).join(".cache"))
}

fn refresh_desktop_caches(apps_dir: &Path) {
    if let Some(cache_home) = resolve_cache_home_with(|k| std::env::var(k).ok()) {
        let _ = fs::remove_file(cache_home.join("icon-cache.kcache"));
    }
    let _ = Command::new("update-desktop-database")
        .arg(apps_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = Command::new("kbuildsycoca6")
        .arg("--noincremental")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    for args in [
        &[
            "--session",
            "--type=signal",
            "/KIconLoader",
            "org.kde.KIconLoader.iconChanged",
            "int32:0",
        ][..],
        &[
            "--session",
            "--type=signal",
            "/KGlobalSettings",
            "org.kde.KGlobalSettings.notifyChange",
            "int32:0",
            "int32:0",
        ][..],
        &[
            "--session",
            "--type=signal",
            "/KGlobalSettings",
            "org.kde.KGlobalSettings.notifyChange",
            "int32:4",
            "int32:0",
        ][..],
    ] {
        let _ = Command::new("dbus-send")
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::{PNG_SIZES, ensure_xdg_integration_in};
    use crate::app_icon::APP_ID;

    #[test]
    fn xdg_self_registration_removes_shadow_index_and_sets_absolute_png_icon() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = std::env::temp_dir().join(format!("yali-xdg-test-{nanos}"));
        let hicolor = root.join("icons").join("hicolor");
        let _ = std::fs::create_dir_all(&hicolor);
        let _ = std::fs::write(hicolor.join("index.theme"), b"stale");

        let exec_path = "/opt/yali/Yali-x86_64.AppImage";
        let first = ensure_xdg_integration_in(&root, exec_path);
        assert!(matches!(first, Ok(true)));

        let second = ensure_xdg_integration_in(&root, exec_path);
        assert!(matches!(second, Ok(false)));

        assert!(!hicolor.join("index.theme").exists());
        for size in PNG_SIZES {
            let png_path = hicolor
                .join(format!("{size}x{size}"))
                .join("apps")
                .join(format!("{APP_ID}.png"));
            let bytes = std::fs::read(&png_path).unwrap_or_default();
            assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        }

        let pixmap_bytes =
            std::fs::read(root.join("pixmaps").join(format!("{APP_ID}.png"))).unwrap_or_default();
        assert!(pixmap_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

        let canonical_icon = root.join("yali").join("yali-icon-256.png");
        let canonical_bytes = std::fs::read(&canonical_icon).unwrap_or_default();
        assert!(canonical_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

        let desktop_path = root.join("applications").join(format!("{APP_ID}.desktop"));
        let desktop = std::fs::read_to_string(&desktop_path).unwrap_or_default();
        assert!(desktop.contains("Exec=/opt/yali/Yali-x86_64.AppImage"));
        assert!(desktop.contains(&format!("Icon={}", canonical_icon.display())));
        assert!(desktop.contains("StartupWMClass=io.github.meohunterr.yali"));

        let yali_mode = std::fs::metadata(root.join("yali"))
            .map(|m| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o777);
        assert_eq!(yali_mode.ok(), Some(0o700));

        let _ = std::fs::remove_dir_all(&root);
    }
}
