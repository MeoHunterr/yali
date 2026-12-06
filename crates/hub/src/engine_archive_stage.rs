use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use yali_core::CoreError;

use crate::error::HubError;

static STAGING_COUNTER: AtomicU64 = AtomicU64::new(0);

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

pub(crate) fn reject_if_symlink(path: &Path, label: &str) -> Result<(), CoreError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(CoreError::Validation(format!(
            "refusing to use symlink {label} {}",
            path.display()
        ))),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(HubError::Io(err).into()),
    }
}

pub(crate) fn create_unique_staging_dir(
    parent_dir: &Path,
    prefix: &str,
) -> Result<StagingDirGuard, CoreError> {
    fs::create_dir_all(parent_dir).map_err(HubError::Io)?;
    reject_if_symlink(parent_dir, "staging parent")?;
    let pid = std::process::id();
    for _ in 0..32 {
        let seq = STAGING_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let candidate = parent_dir.join(format!(".{prefix}-{pid}-{nanos}-{seq}"));
        let created = {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                fs::DirBuilder::new().mode(0o700).create(&candidate)
            }
            #[cfg(not(unix))]
            {
                fs::create_dir(&candidate)
            }
        };
        match created {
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
        let backup = allocate_unique_backup_path(parent)?;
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

fn allocate_unique_backup_path(parent: &Path) -> Result<PathBuf, CoreError> {
    let pid = std::process::id();
    for _ in 0..32 {
        let seq = STAGING_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let candidate = parent.join(format!(".backup-{pid}-{nanos}-{seq}"));
        match fs::symlink_metadata(&candidate) {
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(candidate),
            Ok(_) => continue,
            Err(err) => return Err(HubError::Io(err).into()),
        }
    }
    Err(CoreError::Download(
        "failed to allocate unique backup directory path".to_owned(),
    ))
}
