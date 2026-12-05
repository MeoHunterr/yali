use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use flate2::read::GzDecoder;
use tar::{Archive, EntryType};
use yali_core::CoreError;
use zip::ZipArchive;

use crate::error::HubError;

pub fn sanitize_archive_path(raw_path: &str) -> Result<PathBuf, CoreError> {
    if raw_path.is_empty()
        || raw_path.contains('\0')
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
        || raw_link_target.contains('\0')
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

pub fn extract_engine_archive(
    archive_path: &Path,
    archive_name: &str,
    dest_dir: &Path,
) -> Result<PathBuf, CoreError> {
    fs::create_dir_all(dest_dir).map_err(HubError::Io)?;
    let lower = archive_name.to_ascii_lowercase();
    let (found_server, extracted_items) = if lower.ends_with(".zip") {
        extract_zip_archive(archive_path, dest_dir)?
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        extract_tar_gz_archive(archive_path, dest_dir)?
    } else {
        return Err(CoreError::Validation(format!(
            "unsupported engine archive format: {archive_name}"
        )));
    };

    let server_path = found_server.ok_or_else(|| {
        CoreError::Validation(format!(
            "archive {archive_name} did not contain a llama-server executable"
        ))
    })?;
    colocate_split_companions(&server_path, &extracted_items)?;
    Ok(server_path)
}

fn extract_zip_archive(
    archive_path: &Path,
    dest_dir: &Path,
) -> Result<(Option<PathBuf>, Vec<PathBuf>), CoreError> {
    let file = File::open(archive_path).map_err(HubError::Io)?;
    let mut zip = ZipArchive::new(file)
        .map_err(|e| CoreError::Validation(format!("invalid zip archive: {e}")))?;
    let mut server_path: Option<PathBuf> = None;
    let mut extracted_items: Vec<PathBuf> = Vec::new();
    let mut deferred_symlinks: Vec<(PathBuf, PathBuf)> = Vec::new();

    for idx in 0..zip.len() {
        let mut entry = zip
            .by_index(idx)
            .map_err(|e| CoreError::Validation(format!("corrupt zip entry #{idx}: {e}")))?;
        let raw_name = entry.name().to_owned();
        if entry.is_dir() && raw_name.trim_matches(['.', '/', '\\']).is_empty() {
            continue;
        }
        let clean_rel = sanitize_archive_path(&raw_name)?;
        if entry.is_dir() {
            continue;
        }
        let Some(file_name) = clean_rel.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if entry.is_symlink() {
            let mut link_buf = String::new();
            entry.read_to_string(&mut link_buf).map_err(HubError::Io)?;
            let clean_target = sanitize_symlink_target(&clean_rel, link_buf.trim())?;
            if is_engine_runtime_artifact(file_name) {
                deferred_symlinks.push((clean_rel, clean_target));
            }
            continue;
        }
        if !is_engine_runtime_artifact(file_name) {
            continue;
        }
        let out_path = write_extracted_reader(&mut entry, dest_dir, &clean_rel)?;
        if is_llama_server_binary(file_name) {
            server_path = Some(out_path.clone());
        }
        extracted_items.push(out_path);
    }

    let linked = materialize_symlinks(dest_dir, &deferred_symlinks)?;
    extracted_items.extend(linked);
    Ok((server_path, extracted_items))
}

fn extract_tar_gz_archive(
    archive_path: &Path,
    dest_dir: &Path,
) -> Result<(Option<PathBuf>, Vec<PathBuf>), CoreError> {
    let file = File::open(archive_path).map_err(HubError::Io)?;
    let mut archive = Archive::new(GzDecoder::new(file));
    let entries = archive.entries().map_err(HubError::Io)?;
    let mut server_path: Option<PathBuf> = None;
    let mut extracted_items: Vec<PathBuf> = Vec::new();
    let mut deferred_symlinks: Vec<(PathBuf, PathBuf)> = Vec::new();

    for item in entries {
        let mut entry = item.map_err(HubError::Io)?;
        let raw_bytes = entry.path_bytes();
        let raw_name = std::str::from_utf8(&raw_bytes)
            .map_err(|_| CoreError::Validation("non-utf8 path in tar archive".to_owned()))?
            .to_owned();
        let kind = entry.header().entry_type();
        if kind.is_dir() && raw_name.trim_matches(['.', '/']).is_empty() {
            continue;
        }
        let clean_rel = sanitize_archive_path(&raw_name)?;
        if kind.is_dir() {
            continue;
        }
        let Some(file_name) = clean_rel.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if matches!(kind, EntryType::Symlink | EntryType::Link) {
            record_tar_link(&entry, kind, &clean_rel, file_name, &mut deferred_symlinks)?;
            continue;
        }
        if !kind.is_file() || !is_engine_runtime_artifact(file_name) {
            continue;
        }
        let out_path = write_extracted_reader(&mut entry, dest_dir, &clean_rel)?;
        if is_llama_server_binary(file_name) {
            server_path = Some(out_path.clone());
        }
        extracted_items.push(out_path);
    }

    let linked = materialize_symlinks(dest_dir, &deferred_symlinks)?;
    extracted_items.extend(linked);
    Ok((server_path, extracted_items))
}

fn record_tar_link<R: Read>(
    entry: &tar::Entry<'_, R>,
    kind: EntryType,
    clean_rel: &Path,
    file_name: &str,
    deferred_symlinks: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<(), CoreError> {
    let link_raw = entry
        .link_name()
        .map_err(HubError::Io)?
        .ok_or_else(|| CoreError::Validation("tar link missing target".to_owned()))?;
    let link_str = link_raw
        .to_str()
        .ok_or_else(|| CoreError::Validation("non-utf8 tar link target".to_owned()))?;
    let clean_target = if kind == EntryType::Link {
        sanitize_archive_path(link_str)?
    } else {
        sanitize_symlink_target(clean_rel, link_str)?
    };
    if is_engine_runtime_artifact(file_name) {
        let rel_link = if kind == EntryType::Link {
            relative_from_entry_dir(clean_rel, &clean_target)
        } else {
            clean_target
        };
        deferred_symlinks.push((clean_rel.to_path_buf(), rel_link));
    }
    Ok(())
}

fn relative_from_entry_dir(entry_rel: &Path, root_rel_target: &Path) -> PathBuf {
    let depth = entry_rel.parent().map_or(0, |p| p.components().count());
    let mut rel = PathBuf::new();
    for _ in 0..depth {
        rel.push("..");
    }
    rel.push(root_rel_target);
    rel
}

fn write_extracted_reader(
    reader: &mut dyn Read,
    dest_dir: &Path,
    clean_rel: &Path,
) -> Result<PathBuf, CoreError> {
    let out_path = dest_dir.join(clean_rel);
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(HubError::Io)?;
    }
    let mut out_file = File::create(&out_path).map_err(HubError::Io)?;
    io::copy(reader, &mut out_file).map_err(HubError::Io)?;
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

fn materialize_symlinks(
    dest_dir: &Path,
    links: &[(PathBuf, PathBuf)],
) -> Result<Vec<PathBuf>, CoreError> {
    let mut created = Vec::with_capacity(links.len());
    #[cfg(unix)]
    {
        for (link_rel, target_rel) in links {
            let link_abs = dest_dir.join(link_rel);
            if let Some(parent) = link_abs.parent() {
                fs::create_dir_all(parent).map_err(HubError::Io)?;
            }
            let _ = fs::remove_file(&link_abs);
            std::os::unix::fs::symlink(target_rel, &link_abs).map_err(HubError::Io)?;
            created.push(link_abs);
        }
    }
    #[cfg(not(unix))]
    {
        let mut pending: Vec<(PathBuf, PathBuf)> = links
            .iter()
            .map(|(link_rel, target_rel)| (dest_dir.join(link_rel), target_rel.clone()))
            .collect();
        for _ in 0..pending.len().max(1) {
            let mut progressed = false;
            let mut next_pending = Vec::new();
            for (link_abs, target_rel) in pending {
                if let Some(parent) = link_abs.parent() {
                    fs::create_dir_all(parent).map_err(HubError::Io)?;
                }
                let resolved = link_abs.parent().unwrap_or(&link_abs).join(&target_rel);
                if resolved.is_file() {
                    let _ = fs::remove_file(&link_abs);
                    fs::copy(&resolved, &link_abs).map_err(HubError::Io)?;
                    created.push(link_abs);
                    progressed = true;
                } else {
                    next_pending.push((link_abs, target_rel));
                }
            }
            pending = next_pending;
            if !progressed || pending.is_empty() {
                break;
            }
        }
    }
    Ok(created)
}

fn colocate_split_companions(server_path: &Path, items: &[PathBuf]) -> Result<(), CoreError> {
    let Some(server_dir) = server_path.parent() else {
        return Ok(());
    };
    // `ggml_backend_load_all()` scans `llama-server`'s own directory via `directory_iterator`
    // for `libggml-*.so`/`ggml-*.dll` plugins; surface split `../lib` artifacts next to `llama-server`.
    for item in items {
        if item == server_path || item.parent() == Some(server_dir) || !item.is_file() {
            continue;
        }
        let Some(file_name) = item.file_name() else {
            continue;
        };
        let co_path = server_dir.join(file_name);
        if fs::symlink_metadata(&co_path).is_ok() {
            continue;
        }
        copy_or_link_companion(item, &co_path)?;
    }
    Ok(())
}

#[cfg(unix)]
fn copy_or_link_companion(src_abs: &Path, dst_abs: &Path) -> Result<(), CoreError> {
    std::os::unix::fs::symlink(src_abs, dst_abs).map_err(HubError::Io)?;
    Ok(())
}

#[cfg(not(unix))]
fn copy_or_link_companion(src_abs: &Path, dst_abs: &Path) -> Result<(), CoreError> {
    fs::copy(src_abs, dst_abs).map_err(HubError::Io)?;
    Ok(())
}
