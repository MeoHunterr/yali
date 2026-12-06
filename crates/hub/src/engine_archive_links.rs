use std::fs;
use std::io::ErrorKind;
#[cfg(unix)]
use std::path::Component;
use std::path::{Path, PathBuf};

use yali_core::CoreError;

use crate::engine_archive_fs::ensure_safe_parent_dirs;
#[cfg(not(unix))]
use crate::engine_archive_fs::write_extracted_reader;
use crate::error::HubError;

#[cfg(unix)]
const MAX_SYMLINK_CHAIN_DEPTH: usize = 16;

pub(crate) fn materialize_symlinks(
    dest_dir: &Path,
    links: &[(PathBuf, PathBuf)],
    remaining_budget: &mut u64,
) -> Result<Vec<PathBuf>, CoreError> {
    let canon_root = fs::canonicalize(dest_dir).map_err(HubError::Io)?;
    #[cfg(unix)]
    {
        let _ = remaining_budget;
        materialize_unix_symlinks(dest_dir, &canon_root, links)
    }
    #[cfg(not(unix))]
    {
        materialize_copy_links(dest_dir, &canon_root, links, remaining_budget)
    }
}

#[cfg(unix)]
fn materialize_unix_symlinks(
    dest_dir: &Path,
    canon_root: &Path,
    links: &[(PathBuf, PathBuf)],
) -> Result<Vec<PathBuf>, CoreError> {
    let mut created = Vec::with_capacity(links.len());
    for (link_rel, target_rel) in links {
        ensure_safe_parent_dirs(dest_dir, link_rel)?;
        let link_abs = dest_dir.join(link_rel);
        match fs::symlink_metadata(&link_abs) {
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(CoreError::Validation(format!(
                    "archive symlink conflicts with existing path: {}",
                    link_rel.display()
                )));
            }
            Err(err) => return Err(HubError::Io(err).into()),
        }
        std::os::unix::fs::symlink(target_rel, &link_abs).map_err(HubError::Io)?;
        created.push(link_abs);
    }

    for (link_rel, _) in links {
        ensure_safe_parent_dirs(canon_root, link_rel)?;
        let link_abs = canon_root.join(link_rel);
        verify_symlink_contained(canon_root, &link_abs)?;
    }
    Ok(created)
}

#[cfg(unix)]
fn verify_symlink_contained(canon_root: &Path, link_abs: &Path) -> Result<(), CoreError> {
    let parent = link_abs
        .parent()
        .ok_or_else(|| CoreError::Validation("symlink missing parent directory".to_owned()))?;
    let target = fs::read_link(link_abs).map_err(HubError::Io)?;
    let resolved = resolve_path_within_root(canon_root, parent, &target, MAX_SYMLINK_CHAIN_DEPTH)?;
    if resolved == canon_root || !resolved.starts_with(canon_root) {
        return Err(CoreError::Validation(format!(
            "archive symlink target escapes extraction root: {}",
            link_abs.display()
        )));
    }
    if fs::symlink_metadata(&resolved).is_ok() {
        let canon_final = fs::canonicalize(&resolved).map_err(HubError::Io)?;
        if canon_final == canon_root || !canon_final.starts_with(canon_root) {
            return Err(CoreError::Validation(format!(
                "canonical symlink target escapes extraction root: {}",
                link_abs.display()
            )));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn resolve_path_within_root(
    canon_root: &Path,
    start_dir: &Path,
    rel_target: &Path,
    remaining_hops: usize,
) -> Result<PathBuf, CoreError> {
    let mut cur = start_dir.to_path_buf();
    for comp in rel_target.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !cur.pop() || !cur.starts_with(canon_root) {
                    return Err(CoreError::Validation(
                        "symlink traversal escapes extraction root".to_owned(),
                    ));
                }
            }
            Component::Normal(seg) => {
                cur.push(seg);
                if let Ok(meta) = fs::symlink_metadata(&cur)
                    && meta.file_type().is_symlink()
                {
                    if remaining_hops == 0 {
                        return Err(CoreError::Validation(
                            "archive symlink chain exceeded depth limit".to_owned(),
                        ));
                    }
                    let hop_parent = cur.parent().ok_or_else(|| {
                        CoreError::Validation("symlink hop missing parent".to_owned())
                    })?;
                    let hop_target = fs::read_link(&cur).map_err(HubError::Io)?;
                    cur = resolve_path_within_root(
                        canon_root,
                        hop_parent,
                        &hop_target,
                        remaining_hops - 1,
                    )?;
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(CoreError::Validation(
                    "absolute symlink target rejected".to_owned(),
                ));
            }
        }
    }
    Ok(cur)
}

#[cfg(not(unix))]
fn materialize_copy_links(
    dest_dir: &Path,
    canon_root: &Path,
    links: &[(PathBuf, PathBuf)],
    remaining_budget: &mut u64,
) -> Result<Vec<PathBuf>, CoreError> {
    let mut created = Vec::with_capacity(links.len());
    let mut pending: Vec<(PathBuf, PathBuf)> = links.to_vec();
    for _ in 0..pending.len().max(1) {
        let mut progressed = false;
        let mut next_pending = Vec::new();
        for (link_rel, target_rel) in pending {
            ensure_safe_parent_dirs(dest_dir, &link_rel)?;
            let link_abs = dest_dir.join(&link_rel);
            match fs::symlink_metadata(&link_abs) {
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Ok(_) => {
                    return Err(CoreError::Validation(format!(
                        "archive symlink conflicts with existing path: {}",
                        link_rel.display()
                    )));
                }
                Err(err) => return Err(HubError::Io(err).into()),
            }
            let resolved = link_abs.parent().unwrap_or(dest_dir).join(&target_rel);
            if resolved.is_file() {
                let canon_src = fs::canonicalize(&resolved).map_err(HubError::Io)?;
                if canon_src == canon_root || !canon_src.starts_with(canon_root) {
                    return Err(CoreError::Validation(
                        "symlink copy source escapes extraction root".to_owned(),
                    ));
                }
                let mut src = fs::File::open(&canon_src).map_err(HubError::Io)?;
                let out_path =
                    write_extracted_reader(&mut src, dest_dir, &link_rel, remaining_budget)?;
                created.push(out_path);
                progressed = true;
            } else {
                next_pending.push((link_rel, target_rel));
            }
        }
        pending = next_pending;
        if !progressed || pending.is_empty() {
            break;
        }
    }
    Ok(created)
}

#[cfg(unix)]
pub(crate) fn relative_path_between(from_dir: &Path, to_path: &Path) -> Option<PathBuf> {
    let from_comps: Vec<Component<'_>> = from_dir.components().collect();
    let to_comps: Vec<Component<'_>> = to_path.components().collect();
    let common = from_comps
        .iter()
        .zip(to_comps.iter())
        .take_while(|(a, b)| a == b)
        .count();
    if common == 0 {
        return None;
    }
    let mut rel = PathBuf::new();
    for _ in common..from_comps.len() {
        rel.push("..");
    }
    for comp in &to_comps[common..] {
        rel.push(comp.as_os_str());
    }
    Some(rel)
}

#[cfg(unix)]
pub(crate) fn copy_or_link_companion(
    src_abs: &Path,
    dst_abs: &Path,
    _remaining_budget: &mut u64,
) -> Result<(), CoreError> {
    let dst_dir = dst_abs
        .parent()
        .ok_or_else(|| CoreError::Validation("companion link missing parent".to_owned()))?;
    // Use relative symlinks so atomic staging-to-final directory renames keep links valid.
    let target = relative_path_between(dst_dir, src_abs).ok_or_else(|| {
        CoreError::Validation("companion link escaped staging directory".to_owned())
    })?;
    std::os::unix::fs::symlink(target, dst_abs).map_err(HubError::Io)?;
    Ok(())
}

#[cfg(not(unix))]
pub(crate) fn copy_or_link_companion(
    src_abs: &Path,
    dst_abs: &Path,
    remaining_budget: &mut u64,
) -> Result<(), CoreError> {
    let dst_dir = dst_abs
        .parent()
        .ok_or_else(|| CoreError::Validation("companion copy missing parent".to_owned()))?;
    let file_name = dst_abs
        .file_name()
        .ok_or_else(|| CoreError::Validation("companion copy missing filename".to_owned()))?;
    let mut src = fs::File::open(src_abs).map_err(HubError::Io)?;
    let _ = write_extracted_reader(&mut src, dst_dir, Path::new(file_name), remaining_budget)?;
    Ok(())
}
