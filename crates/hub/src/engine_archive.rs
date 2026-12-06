use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use tar::{Archive, EntryType};
use yali_core::CoreError;
use zip::ZipArchive;

use crate::engine_archive_fs::{
    ArchiveLimits, BudgetedReader, map_archive_io_err, write_extracted_reader,
};
pub use crate::engine_archive_fs::{
    is_engine_runtime_artifact, is_llama_server_binary, sanitize_archive_path,
    sanitize_symlink_target,
};
use crate::engine_archive_links::{copy_or_link_companion, materialize_symlinks};
use crate::engine_archive_stage::{
    StagingDirGuard, create_unique_staging_dir, promote_staging_dir, reject_if_symlink,
};
use crate::error::HubError;

pub fn extract_engine_archive(
    archive_path: &Path,
    archive_name: &str,
    dest_dir: &Path,
) -> Result<PathBuf, CoreError> {
    extract_engine_archive_with_limits(archive_path, archive_name, dest_dir, ArchiveLimits::DEFAULT)
}

pub(crate) fn extract_engine_archive_with_limits(
    archive_path: &Path,
    archive_name: &str,
    dest_dir: &Path,
    limits: ArchiveLimits,
) -> Result<PathBuf, CoreError> {
    reject_if_symlink(dest_dir, "destination directory")?;
    let parent = dest_dir.parent().ok_or_else(|| {
        CoreError::Validation(format!(
            "archive destination has no parent directory: {}",
            dest_dir.display()
        ))
    })?;
    let (mut staging, rel_server) =
        extract_into_staging_with_limits(archive_path, archive_name, parent, "extract", limits)?;
    promote_staging_dir(&mut staging, dest_dir)?;
    Ok(dest_dir.join(rel_server))
}

pub(crate) fn extract_into_staging_dir(
    archive_path: &Path,
    archive_name: &str,
    install_root: &Path,
    prefix: &str,
) -> Result<(StagingDirGuard, PathBuf), CoreError> {
    extract_into_staging_with_limits(
        archive_path,
        archive_name,
        install_root,
        prefix,
        ArchiveLimits::DEFAULT,
    )
}

fn extract_into_staging_with_limits(
    archive_path: &Path,
    archive_name: &str,
    parent_dir: &Path,
    prefix: &str,
    limits: ArchiveLimits,
) -> Result<(StagingDirGuard, PathBuf), CoreError> {
    let staging = create_unique_staging_dir(parent_dir, prefix)?;
    let lower = archive_name.to_ascii_lowercase();
    let (found_server, extracted_items, mut remaining_budget) = if lower.ends_with(".zip") {
        extract_zip_archive(archive_path, staging.path(), limits)?
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        extract_tar_gz_archive(archive_path, staging.path(), limits)?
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
    colocate_split_companions(&server_path, &extracted_items, &mut remaining_budget)?;
    let rel_server = server_path
        .strip_prefix(staging.path())
        .map_err(|_| {
            CoreError::Validation("extracted binary path escaped staging directory".to_owned())
        })?
        .to_path_buf();
    Ok((staging, rel_server))
}

fn extract_zip_archive(
    archive_path: &Path,
    dest_dir: &Path,
    limits: ArchiveLimits,
) -> Result<(Option<PathBuf>, Vec<PathBuf>, u64), CoreError> {
    let file = File::open(archive_path).map_err(HubError::Io)?;
    let mut zip = ZipArchive::new(file)
        .map_err(|e| CoreError::Validation(format!("invalid zip archive: {e}")))?;
    if zip.len() > limits.max_entries {
        return Err(CoreError::Validation(format!(
            "archive entry count {} exceeds limit {}",
            zip.len(),
            limits.max_entries
        )));
    }
    let mut server_path: Option<PathBuf> = None;
    let mut extracted_items: Vec<PathBuf> = Vec::new();
    let mut deferred_symlinks: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut remaining_budget = limits.max_decompressed_bytes;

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
            record_zip_symlink(
                &mut entry,
                &clean_rel,
                file_name,
                limits.max_symlink_target_bytes,
                &mut deferred_symlinks,
            )?;
            continue;
        }
        if !is_engine_runtime_artifact(file_name) {
            continue;
        }
        let out_path =
            write_extracted_reader(&mut entry, dest_dir, &clean_rel, &mut remaining_budget)?;
        if is_llama_server_binary(file_name) {
            server_path = Some(out_path.clone());
        }
        extracted_items.push(out_path);
    }

    let linked = materialize_symlinks(dest_dir, &deferred_symlinks, &mut remaining_budget)?;
    extracted_items.extend(linked);
    Ok((server_path, extracted_items, remaining_budget))
}

fn record_zip_symlink(
    entry: &mut dyn Read,
    clean_rel: &Path,
    file_name: &str,
    max_target_bytes: usize,
    deferred_symlinks: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<(), CoreError> {
    let cap = u64::try_from(max_target_bytes)
        .unwrap_or(4096)
        .saturating_add(1);
    let mut link_bytes = Vec::new();
    entry
        .take(cap)
        .read_to_end(&mut link_bytes)
        .map_err(HubError::Io)?;
    if link_bytes.len() > max_target_bytes {
        return Err(CoreError::Validation(
            "archive symlink target exceeded safety limit".to_owned(),
        ));
    }
    let link_str = std::str::from_utf8(&link_bytes)
        .map_err(|_| CoreError::Validation("non-utf8 zip symlink target".to_owned()))?;
    let clean_target = sanitize_symlink_target(clean_rel, link_str.trim())?;
    if is_engine_runtime_artifact(file_name) {
        deferred_symlinks.push((clean_rel.to_path_buf(), clean_target));
    }
    Ok(())
}

struct ArchiveAccum {
    server_path: Option<PathBuf>,
    extracted_items: Vec<PathBuf>,
    deferred_symlinks: Vec<(PathBuf, PathBuf)>,
    remaining_budget: u64,
}

fn extract_tar_gz_archive(
    archive_path: &Path,
    dest_dir: &Path,
    limits: ArchiveLimits,
) -> Result<(Option<PathBuf>, Vec<PathBuf>, u64), CoreError> {
    let file = File::open(archive_path).map_err(HubError::Io)?;
    // Cap the full decompressed gzip stream so skipped non-artifact tar entries cannot form a bomb.
    let bounded = BudgetedReader::new(GzDecoder::new(file), limits.max_decompressed_bytes);
    let mut archive = Archive::new(bounded);
    let entries = archive.entries().map_err(map_archive_io_err)?;
    let mut accum = ArchiveAccum {
        server_path: None,
        extracted_items: Vec::new(),
        deferred_symlinks: Vec::new(),
        remaining_budget: limits.max_decompressed_bytes,
    };

    for (idx, item) in entries.enumerate() {
        if idx >= limits.max_entries {
            return Err(CoreError::Validation(format!(
                "archive entry count exceeded limit {}",
                limits.max_entries
            )));
        }
        let mut entry = item.map_err(map_archive_io_err)?;
        process_tar_entry(&mut entry, dest_dir, limits, &mut accum)?;
    }

    let linked = materialize_symlinks(
        dest_dir,
        &accum.deferred_symlinks,
        &mut accum.remaining_budget,
    )?;
    accum.extracted_items.extend(linked);
    Ok((
        accum.server_path,
        accum.extracted_items,
        accum.remaining_budget,
    ))
}

fn process_tar_entry<R: Read>(
    entry: &mut tar::Entry<'_, R>,
    dest_dir: &Path,
    limits: ArchiveLimits,
    accum: &mut ArchiveAccum,
) -> Result<(), CoreError> {
    let raw_bytes = entry.path_bytes();
    let raw_name = std::str::from_utf8(&raw_bytes)
        .map_err(|_| CoreError::Validation("non-utf8 path in tar archive".to_owned()))?
        .to_owned();
    let kind = entry.header().entry_type();
    if kind.is_dir() && raw_name.trim_matches(['.', '/']).is_empty() {
        return Ok(());
    }
    let clean_rel = sanitize_archive_path(&raw_name)?;
    if kind.is_dir() {
        return Ok(());
    }
    let Some(file_name) = clean_rel.file_name().and_then(|s| s.to_str()) else {
        return Ok(());
    };
    if matches!(kind, EntryType::Symlink | EntryType::Link) {
        return record_tar_link(
            entry,
            kind,
            &clean_rel,
            file_name,
            limits.max_symlink_target_bytes,
            &mut accum.deferred_symlinks,
        );
    }
    if !kind.is_file() || !is_engine_runtime_artifact(file_name) {
        return Ok(());
    }
    let out_path =
        write_extracted_reader(entry, dest_dir, &clean_rel, &mut accum.remaining_budget)?;
    if is_llama_server_binary(file_name) {
        accum.server_path = Some(out_path.clone());
    }
    accum.extracted_items.push(out_path);
    Ok(())
}

fn record_tar_link<R: Read>(
    entry: &tar::Entry<'_, R>,
    kind: EntryType,
    clean_rel: &Path,
    file_name: &str,
    max_target_bytes: usize,
    deferred_symlinks: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<(), CoreError> {
    let link_raw = entry
        .link_name()
        .map_err(HubError::Io)?
        .ok_or_else(|| CoreError::Validation("tar link missing target".to_owned()))?;
    let link_str = link_raw
        .to_str()
        .ok_or_else(|| CoreError::Validation("non-utf8 tar link target".to_owned()))?;
    if link_str.len() > max_target_bytes {
        return Err(CoreError::Validation(
            "archive symlink target exceeded safety limit".to_owned(),
        ));
    }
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

fn colocate_split_companions(
    server_path: &Path,
    items: &[PathBuf],
    remaining_budget: &mut u64,
) -> Result<(), CoreError> {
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
        copy_or_link_companion(item, &co_path, remaining_budget)?;
    }
    Ok(())
}
