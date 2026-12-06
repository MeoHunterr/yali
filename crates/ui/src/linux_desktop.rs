use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::app_icon::{APP_ID, BRAND_MARK_SVG, encode_png};

const PNG_SIZES: [u32; 5] = [32, 48, 64, 128, 256];
const SYSTEM_HICOLOR_INDEX: &str = "/usr/share/icons/hicolor/index.theme";

const MINIMAL_HICOLOR_INDEX: &str = "\
[Icon Theme]
Name=Hicolor
Comment=Fallback icon theme
Hidden=true
Directories=32x32/apps,48x48/apps,64x64/apps,128x128/apps,256x256/apps,scalable/apps

[32x32/apps]
Size=32
Context=Applications
Type=Fixed

[48x48/apps]
Size=48
Context=Applications
Type=Fixed

[64x64/apps]
Size=64
Context=Applications
Type=Fixed

[128x128/apps]
Size=128
Context=Applications
Type=Fixed

[256x256/apps]
Size=256
Context=Applications
Type=Fixed

[scalable/apps]
Size=256
MinSize=16
MaxSize=512
Context=Applications
Type=Scalable
";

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
        refresh_desktop_caches(&hicolor_dir, &apps_dir);
    }
}

pub(crate) fn ensure_xdg_integration_in(data_home: &Path, exec_path: &str) -> io::Result<bool> {
    let hicolor_dir = data_home.join("icons").join("hicolor");
    let mut changed = ensure_hicolor_index_theme(&hicolor_dir)?;

    for size in PNG_SIZES {
        let icon_path = hicolor_dir
            .join(format!("{size}x{size}"))
            .join("apps")
            .join(format!("{APP_ID}.png"));
        if write_if_changed(&icon_path, &encode_png(size))? {
            changed = true;
        }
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
    let desktop_entry = render_desktop_entry(exec_path);
    if write_if_changed(&desktop_path, desktop_entry.as_bytes())? {
        changed = true;
    }

    Ok(changed)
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

fn ensure_hicolor_index_theme(hicolor_dir: &Path) -> io::Result<bool> {
    let target = hicolor_dir.join("index.theme");
    if target.exists() {
        return Ok(false);
    }
    let content = fs::read(SYSTEM_HICOLOR_INDEX)
        .unwrap_or_else(|_| MINIMAL_HICOLOR_INDEX.as_bytes().to_vec());
    write_if_changed(&target, &content)
}

fn write_if_changed(path: &Path, content: &[u8]) -> io::Result<bool> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::read(path).ok().as_deref() == Some(content) {
        return Ok(false);
    }
    fs::write(path, content)?;
    Ok(true)
}

fn render_desktop_entry(exec_path: &str) -> String {
    let exec_value = if exec_path.contains([' ', '\t', '"', '\\']) {
        let escaped = exec_path.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{escaped}\"")
    } else {
        exec_path.to_owned()
    };
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Yali\n\
         GenericName=Local AI Studio\n\
         Comment=Pure Rust, native, GPU-rendered Local AI Studio\n\
         Exec={exec_value}\n\
         Icon={APP_ID}\n\
         Terminal=false\n\
         Categories=Development;Utility;\n\
         Keywords=AI;LLM;GGUF;Ollama;Inference;Chat;Local;\n\
         StartupNotify=true\n\
         StartupWMClass={APP_ID}\n"
    )
}

fn touch_directory(dir: &Path) {
    let probe = dir.join(".yali-icon-cache-stamp");
    if fs::write(&probe, b"").is_ok() {
        let _ = fs::remove_file(&probe);
    }
}

fn refresh_desktop_caches(hicolor_dir: &Path, apps_dir: &Path) {
    let _ = Command::new("gtk-update-icon-cache")
        .args(["-f", "-t"])
        .arg(hicolor_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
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
}

#[cfg(test)]
mod tests {
    use super::{PNG_SIZES, ensure_xdg_integration_in};
    use crate::app_icon::APP_ID;

    #[test]
    fn xdg_self_registration_writes_pngs_svg_index_and_desktop_idempotently() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = std::env::temp_dir().join(format!("yali-xdg-test-{nanos}"));
        let exec_path = "/opt/yali/Yali-x86_64.AppImage";

        let first = ensure_xdg_integration_in(&root, exec_path);
        assert!(matches!(first, Ok(true)));

        let second = ensure_xdg_integration_in(&root, exec_path);
        assert!(matches!(second, Ok(false)));

        let hicolor = root.join("icons").join("hicolor");
        assert!(hicolor.join("index.theme").is_file());
        for size in PNG_SIZES {
            let png_path = hicolor
                .join(format!("{size}x{size}"))
                .join("apps")
                .join(format!("{APP_ID}.png"));
            let bytes = std::fs::read(&png_path).unwrap_or_default();
            assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        }

        let svg_path = hicolor
            .join("scalable")
            .join("apps")
            .join(format!("{APP_ID}.svg"));
        let svg = std::fs::read_to_string(&svg_path).unwrap_or_default();
        assert!(svg.contains("<polygon"));

        let desktop_path = root.join("applications").join(format!("{APP_ID}.desktop"));
        let desktop = std::fs::read_to_string(&desktop_path).unwrap_or_default();
        assert!(desktop.contains("Exec=/opt/yali/Yali-x86_64.AppImage"));
        assert!(desktop.contains("Icon=io.github.meohunterr.yali"));
        assert!(desktop.contains("StartupWMClass=io.github.meohunterr.yali"));
        assert!(desktop.contains("Categories=Development;Utility;"));

        let _ = std::fs::remove_dir_all(&root);
    }
}
