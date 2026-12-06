use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use yali_core::{CoreError, validate_relative_filename};

use crate::error::HubError;

pub(crate) const MAX_ARCHIVE_ENTRIES: usize = 512;
pub(crate) const MAX_SYMLINK_TARGET_BYTES: usize = 4096;
pub(crate) const MAX_DECOMPRESSED_BYTES: u64 = 4 * 1024 * 1024 * 1024;

static STAGING_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy)]
pub(crate) struct ArchiveLimits {
    pub max_entries: usize,
    pub max_symlink_target_bytes: usize,
    pub max_decompressed_bytes: u64,
}

impl ArchiveLimits {
    pub(crate) const DEFAULT: Self = Self {
        max_entries: MAX_ARCHIVE_ENTRIES,
        max_symlink_target_bytes: MAX_SYMLINK_TARGET_BYTES,
        max_decompressed_bytes: MAX_DECOMPRESSED_BYTES,
    };
}

#[cfg(unix)]
const fn unix_o_nofollow() -> i32 {
    #[cfg(all(
        target_os = "linux",
        any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "powerpc",
            target_arch = "powerpc64"
        )
    ))]
    {
        0o100000
    }
    #[cfg(all(
        target_os = "linux",
        not(any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "powerpc",
            target_arch = "powerpc64"
        ))
    ))]
    {
        0o400000
    }
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    {
        0x0100
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    )))]
    {
        0
    }
}

pub(crate) fn apply_no_follow_std(opts: &mut OpenOptions) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(unix_o_nofollow());
    }
    #[cfg(not(unix))]
    {
        let _ = opts;
    }
}

pub(crate) fn apply_no_follow_tokio(opts: &mut tokio::fs::OpenOptions) {
    #[cfg(unix)]
    {
        opts.custom_flags(unix_o_nofollow());
    }
    #[cfg(not(unix))]
    {
        let _ = opts;
    }
}

pub fn sanitize_archive_path(raw_path: &str) -> Result<PathBuf, CoreError> {
    if raw_path.is_empty()
        || raw_path.bytes().any(|b| b < 0x20 || b == 0x7F)
        || raw_path.contains(':')
        || raw_path.starts_with('/')
        || raw_path.starts_with('\\')
    {
        return Err(CoreError::Validation(format!(
            "unsafe archive entry path: {raw_path}"
        )));
    }

    let mut clean = PathBuf::new();
    for segment in raw_path.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(CoreError::Validation(format!(
                "path traversal segment in archive entry: {raw_path}"
            )));
        }
        validate_relative_filename(segment)?;
        let mut comps = Path::new(segment).components();
        if !matches!(comps.next(), Some(Component::Normal(_))) || comps.next().is_some() {
            return Err(CoreError::Validation(format!(
                "invalid path component in archive entry: {raw_path}"
            )));
        }
        clean.push(segment);
    }

    if clean.as_os_str().is_empty() {
        return Err(CoreError::Validation(format!(
            "empty normalized archive entry path: {raw_path}"
        )));
    }
    Ok(clean)
}

pub fn sanitize_symlink_target(
    entry_rel_path: &Path,
    raw_link_target: &str,
) -> Result<PathBuf, CoreError> {
    if raw_link_target.is_empty()
        || raw_link_target.len() > MAX_SYMLINK_TARGET_BYTES
        || raw_link_target.bytes().any(|b| b < 0x20 || b == 0x7F)
        || raw_link_target.contains(':')
        || raw_link_target.starts_with('/')
        || raw_link_target.starts_with('\\')
    {
        return Err(CoreError::Validation(format!(
            "unsafe archive symlink target: {raw_link_target}"
        )));
    }

    let mut stack: Vec<String> = entry_rel_path
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str().map(str::to_owned),
            _ => None,
        })
        .collect();

    let mut normalized_link = PathBuf::new();
    for segment in raw_link_target.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            if stack.pop().is_none() {
                return Err(CoreError::Validation(format!(
                    "symlink target escapes archive root: {raw_link_target}"
                )));
            }
            normalized_link.push("..");
        } else {
            stack.push(segment.to_owned());
            normalized_link.push(segment);
        }
    }

    if stack.is_empty() || normalized_link.as_os_str().is_empty() {
        return Err(CoreError::Validation(format!(
            "invalid symlink target: {raw_link_target}"
        )));
    }
    Ok(normalized_link)
}

pub fn is_llama_server_binary(file_name: &str) -> bool {
    file_name.eq_ignore_ascii_case("llama-server")
        || file_name.eq_ignore_ascii_case("llama-server.exe")
}

pub fn is_engine_runtime_artifact(file_name: &str) -> bool {
    if is_llama_server_binary(file_name) {
        return true;
    }
    let lower = file_name.to_ascii_lowercase();
    lower.ends_with(".dll")
        || lower.ends_with(".dylib")
        || lower.ends_with(".so")
        || lower.contains(".so.")
        || lower.ends_with(".metallib")
        || lower.ends_with(".metal")
        || lower.ends_with(".spv")
}

pub(crate) struct StagingDirGuard {
    path: PathBuf,
    committed: bool,
}

impl StagingDirGuard {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn commit(&mut self) {
        self.committed = true;
    }
}

impl Drop for StagingDirGuard {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

pub(crate) fn create_unique_staging_dir(
    parent_dir: &Path,
    prefix: &str,
) -> Result<StagingDirGuard, CoreError> {
    fs::create_dir_all(parent_dir).map_err(HubError::Io)?;
    if fs::symlink_metadata(parent_dir)
        .map_err(HubError::Io)?
        .file_type()
        .is_symlink()
    {
        return Err(CoreError::Validation(format!(
            "refusing to stage inside symlink directory {}",
            parent_dir.display()
        )));
    }
    let pid = std::process::id();
    for _ in 0..32 {
        let seq = STAGING_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let candidate = parent_dir.join(format!(".{prefix}-{pid}-{nanos}-{seq}"));
        match fs::create_dir(&candidate) {
            Ok(()) => {
                return Ok(StagingDirGuard {
                    path: candidate,
                    committed: false,
                });
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(HubError::Io(err).into()),
        }
    }
    Err(CoreError::Download(
        "failed to allocate unique staging directory".to_owned(),
    ))
}

pub(crate) fn promote_staging_dir(
    staging: &mut StagingDirGuard,
    dest_dir: &Path,
) -> Result<(), CoreError> {
    if let Ok(meta) = fs::symlink_metadata(dest_dir) {
        if meta.file_type().is_symlink() {
            return Err(CoreError::Validation(format!(
                "refusing to replace symlink destination {}",
                dest_dir.display()
            )));
        }
        let parent = dest_dir.parent().ok_or_else(|| {
            CoreError::Validation("destination directory has no parent".to_owned())
        })?;
        let seq = STAGING_COUNTER.fetch_add(1, Ordering::Relaxed);
        let backup = parent.join(format!(".backup-{}-{seq}", std::process::id()));
        fs::rename(dest_dir, &backup).map_err(HubError::Io)?;
        if let Err(err) = fs::rename(staging.path(), dest_dir) {
            let _ = fs::rename(&backup, dest_dir);
            return Err(HubError::Io(err).into());
        }
        staging.commit();
        let _ = fs::remove_dir_all(&backup);
        return Ok(());
    }
    fs::rename(staging.path(), dest_dir).map_err(HubError::Io)?;
    staging.commit();
    Ok(())
}

pub(crate) fn ensure_safe_parent_dirs(root_dir: &Path, clean_rel: &Path) -> Result<(), CoreError> {
    let mut cur = root_dir.to_path_buf();
    let Some(parent) = clean_rel.parent() else {
        return Ok(());
    };
    for comp in parent.components() {
        let Component::Normal(seg) = comp else {
            return Err(CoreError::Validation(format!(
                "invalid parent component in {}",
                clean_rel.display()
            )));
        };
        cur.push(seg);
        match fs::symlink_metadata(&cur) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(CoreError::Validation(format!(
                    "symlink parent component rejected: {}",
                    cur.display()
                )));
            }
            Ok(meta) if !meta.is_dir() => {
                return Err(CoreError::Validation(format!(
                    "non-directory parent component rejected: {}",
                    cur.display()
                )));
            }
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => {
                fs::create_dir(&cur).map_err(HubError::Io)?;
            }
            Err(err) => return Err(HubError::Io(err).into()),
        }
    }
    Ok(())
}

pub(crate) fn write_extracted_reader(
    reader: &mut dyn Read,
    dest_dir: &Path,
    clean_rel: &Path,
    remaining_budget: &mut u64,
) -> Result<PathBuf, CoreError> {
    ensure_safe_parent_dirs(dest_dir, clean_rel)?;
    let out_path = dest_dir.join(clean_rel);
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    apply_no_follow_std(&mut opts);
    let mut out_file = opts.open(&out_path).map_err(HubError::Io)?;

    let max_read = remaining_budget.saturating_add(1);
    let copied = io::copy(&mut reader.take(max_read), &mut out_file).map_err(HubError::Io)?;
    if copied > *remaining_budget {
        let _ = fs::remove_file(&out_path);
        return Err(CoreError::Validation(
            "archive exceeded total decompression size safety limit".to_owned(),
        ));
    }
    *remaining_budget = remaining_budget.saturating_sub(copied);
    out_file.sync_all().map_err(HubError::Io)?;
    set_executable_permissions(&out_path)?;
    Ok(out_path)
}

#[cfg(unix)]
fn set_executable_permissions(path: &Path) -> Result<(), CoreError> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).map_err(HubError::Io)?;
    Ok(())
}

#[cfg(not(unix))]
fn set_executable_permissions(_path: &Path) -> Result<(), CoreError> {
    Ok(())
}
