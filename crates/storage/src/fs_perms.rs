use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use yali_core::CoreError;

use crate::error::StorageError;

pub(crate) fn prepare_database_path(path: &Path) -> Result<(), StorageError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        reject_symlink(parent)?;
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(parent).map_err(|err| {
            CoreError::Storage(format!(
                "failed to create database directory {}: {err}",
                parent.display()
            ))
        })?;
        restrict_dir_permissions(parent)?;
    }

    reject_symlink(path)?;
    reject_symlink(&sidecar_path(path, "-wal"))?;
    reject_symlink(&sidecar_path(path, "-shm"))?;
    create_or_tighten_file(path)?;
    tighten_database_sidecars(path)?;
    Ok(())
}

pub(crate) fn tighten_database_sidecars(path: &Path) -> Result<(), StorageError> {
    for suffix in ["-wal", "-shm"] {
        let sidecar = sidecar_path(path, suffix);
        tighten_existing_file(&sidecar)?;
    }
    Ok(())
}

fn sidecar_path(base: &Path, suffix: &str) -> PathBuf {
    let mut raw = OsString::from(base.as_os_str());
    raw.push(suffix);
    PathBuf::from(raw)
}

fn reject_symlink(path: &Path) -> Result<(), StorageError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(CoreError::Validation(format!(
            "refusing to open symlink database path {}",
            path.display()
        ))
        .into()),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(CoreError::Storage(format!(
            "failed inspecting database path {}: {err}",
            path.display()
        ))
        .into()),
    }
}

#[cfg(unix)]
fn restrict_dir_permissions(dir: &Path) -> Result<(), StorageError> {
    use std::fs::OpenOptions;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    if is_shared_root_dir(dir) {
        return Ok(());
    }
    let meta = std::fs::symlink_metadata(dir).map_err(|err| {
        CoreError::Storage(format!(
            "failed inspecting database directory {}: {err}",
            dir.display()
        ))
    })?;
    if meta.file_type().is_symlink() {
        return Err(CoreError::Validation(format!(
            "refusing to use symlink database directory {}",
            dir.display()
        ))
        .into());
    }
    let handle = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
        .map_err(|err| {
            CoreError::Storage(format!(
                "failed opening database directory {}: {err}",
                dir.display()
            ))
        })?;
    handle
        .set_permissions(std::fs::Permissions::from_mode(0o700))
        .map_err(|err| {
            CoreError::Storage(format!(
                "failed setting 0700 permissions on {}: {err}",
                dir.display()
            ))
        })?;
    Ok(())
}

#[cfg(not(unix))]
fn restrict_dir_permissions(_dir: &Path) -> Result<(), StorageError> {
    Ok(())
}

#[cfg(unix)]
fn is_shared_root_dir(dir: &Path) -> bool {
    let temp = std::env::temp_dir();
    if dir == Path::new("/") || dir == Path::new("/tmp") || dir == Path::new("/var/tmp") {
        return true;
    }
    if dir == temp {
        return true;
    }
    if let Some(home) = std::env::var_os("HOME")
        && dir == Path::new(&home)
    {
        return true;
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME")
        && dir == Path::new(&xdg)
    {
        return true;
    }
    false
}

#[cfg(unix)]
fn create_or_tighten_file(path: &Path) -> Result<(), StorageError> {
    use std::fs::OpenOptions;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|err| {
            CoreError::Storage(format!(
                "failed opening database file {}: {err}",
                path.display()
            ))
        })?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))
        .map_err(|err| {
            CoreError::Storage(format!(
                "failed setting 0600 permissions on {}: {err}",
                path.display()
            ))
        })?;
    Ok(())
}

#[cfg(not(unix))]
fn create_or_tighten_file(_path: &Path) -> Result<(), StorageError> {
    Ok(())
}

#[cfg(unix)]
fn tighten_existing_file(path: &Path) -> Result<(), StorageError> {
    use std::fs::OpenOptions;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    reject_symlink(path)?;
    match OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(file) => {
            file.set_permissions(std::fs::Permissions::from_mode(0o600))
                .map_err(|err| {
                    CoreError::Storage(format!(
                        "failed setting 0600 permissions on {}: {err}",
                        path.display()
                    ))
                })?;
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(CoreError::Storage(format!(
            "failed tightening database file {}: {err}",
            path.display()
        ))
        .into()),
    }
}

#[cfg(not(unix))]
fn tighten_existing_file(_path: &Path) -> Result<(), StorageError> {
    Ok(())
}
