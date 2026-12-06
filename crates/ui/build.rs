#[cfg(windows)]
#[path = "src/icon_raster.rs"]
mod icon_raster;

fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icon_raster.rs");
    embed_windows_icon()
}

#[cfg(windows)]
fn embed_windows_icon() -> std::io::Result<()> {
    if std::env::var_os("CARGO_CFG_TARGET_OS").as_deref() != Some(std::ffi::OsStr::new("windows")) {
        return Ok(());
    }
    let out_dir = std::env::var_os("OUT_DIR")
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "OUT_DIR is not set"))?;
    let ico_path = std::path::PathBuf::from(out_dir).join("yali.ico");
    std::fs::write(&ico_path, icon_raster::encode_ico(&[16, 32, 48, 256]))?;
    let ico_str = ico_path.to_str().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "OUT_DIR path is not valid UTF-8",
        )
    })?;
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon(ico_str);
    resource.compile_for("yali")
}

#[cfg(not(windows))]
fn embed_windows_icon() -> std::io::Result<()> {
    Ok(())
}
