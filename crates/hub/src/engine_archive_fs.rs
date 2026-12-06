use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::path::{Component, Path, PathBuf};

use yali_core::{CoreError, validate_relative_filename};

use crate::error::HubError;

pub(crate) const MAX_ARCHIVE_ENTRIES: usize = 512;
pub(crate) const MAX_SYMLINK_TARGET_BYTES: usize = 4096;
pub(crate) const MAX_DECOMPRESSED_BYTES: u64 = 4 * 1024 * 1024 * 1024;
pub(crate) const DECOMPRESSION_BUDGET_ERR: &str =
    "archive exceeded total decompression size safety limit";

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

pub(crate) struct BudgetedReader<R> {
    inner: R,
    remaining: u64,
    exceeded: bool,
}

impl<R: Read> BudgetedReader<R> {
    pub(crate) fn new(inner: R, max_bytes: u64) -> Self {
        Self {
            inner,
            remaining: max_bytes,
            exceeded: false,
        }
    }
}

impl<R: Read> Read for BudgetedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.exceeded {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                DECOMPRESSION_BUDGET_ERR,
            ));
        }
        let n = self.inner.read(buf)?;
        let read_u64 = u64::try_from(n).unwrap_or(u64::MAX);
        if read_u64 > self.remaining {
            self.exceeded = true;
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                DECOMPRESSION_BUDGET_ERR,
            ));
        }
        self.remaining -= read_u64;
        Ok(n)
    }
}

pub(crate) fn map_archive_io_err(err: io::Error) -> CoreError {
    if err.kind() == ErrorKind::InvalidData && err.to_string().contains(DECOMPRESSION_BUDGET_ERR) {
        CoreError::Validation(DECOMPRESSION_BUDGET_ERR.to_owned())
    } else {
        HubError::Io(err).into()
    }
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
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    fs::DirBuilder::new()
                        .mode(0o700)
                        .create(&cur)
                        .map_err(HubError::Io)?;
                }
                #[cfg(not(unix))]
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
    let copied = match io::copy(&mut reader.take(max_read), &mut out_file) {
        Ok(n) => n,
        Err(err) => {
            drop(out_file);
            let _ = fs::remove_file(&out_path);
            return Err(map_archive_io_err(err));
        }
    };
    if copied > *remaining_budget {
        drop(out_file);
        let _ = fs::remove_file(&out_path);
        return Err(CoreError::Validation(DECOMPRESSION_BUDGET_ERR.to_owned()));
    }
    *remaining_budget = remaining_budget.saturating_sub(copied);
    out_file.sync_all().map_err(HubError::Io)?;
    set_executable_permissions(&out_file)?;
    Ok(out_path)
}

#[cfg(unix)]
fn set_executable_permissions(file: &File) -> Result<(), CoreError> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(0o755))
        .map_err(HubError::Io)?;
    Ok(())
}

#[cfg(not(unix))]
fn set_executable_permissions(_file: &File) -> Result<(), CoreError> {
    Ok(())
}
