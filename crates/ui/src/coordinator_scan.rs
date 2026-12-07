use std::collections::HashSet;
use std::path::{Path, PathBuf};

use futures::channel::mpsc as futures_mpsc;
use yali_core::{BackendKind, GgufMetadata, HardwareProfile};
use yali_hardware::parse_gguf_file;
use yali_hub::parse_shard_filename;
use yali_storage::SqliteRepository;

use crate::coordinator::{CoordinatorWorker, OFFLOAD_KEY};
use crate::coordinator_mmproj::detect_companion_mmproj;
use crate::coordinator_model_meta::{GgufRegistrationSpec, build_registered_gguf_model};
use crate::message::UiMessage;

pub const MAX_SCAN_DEPTH: usize = 4;
const MAX_SCAN_ENTRIES: usize = 10_000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderScanReport {
    pub imported: usize,
    pub skipped_duplicates: usize,
    pub skipped_invalid: usize,
}

struct DiscoveredGguf {
    path: PathBuf,
    gguf: GgufMetadata,
}

struct RawScanOutcome {
    discovered: Vec<DiscoveredGguf>,
    skipped_duplicates: usize,
    skipped_invalid: usize,
}

pub async fn scan_and_import_folder(
    repo: &SqliteRepository,
    offload_plans: &mut std::collections::HashMap<String, yali_core::OffloadPlan>,
    hardware: Option<&HardwareProfile>,
    root_dir: &Path,
    context_length: u32,
) -> Result<FolderScanReport, String> {
    let existing_models = repo.list_models().await.map_err(|e| e.to_string())?;
    let mut existing_ids: HashSet<String> = existing_models.iter().map(|m| m.id.clone()).collect();
    let local_locations: Vec<String> = existing_models
        .iter()
        .filter(|m| m.backend == BackendKind::LlamaServerLocal)
        .map(|m| m.location.clone())
        .collect();
    let root_owned = root_dir.to_path_buf();

    let outcome = tokio::task::spawn_blocking(move || {
        let existing_locations = collect_existing_locations(&local_locations);
        walk_and_parse_ggufs(&root_owned, &existing_locations)
    })
    .await
    .map_err(|e| format!("folder scan task failed: {e}"))??;

    let mut imported = 0_usize;
    for item in outcome.discovered {
        let detected_mmproj = detect_companion_mmproj(&item.path, None)
            .await
            .ok()
            .flatten();
        let path_str = item.path.to_string_lossy().into_owned();
        let unique_id = allocate_unique_model_id(&item.path, &mut existing_ids);
        let (model, plan) = build_registered_gguf_model(
            GgufRegistrationSpec {
                explicit_id: Some(unique_id),
                path: path_str,
                detected_mmproj,
                display_name: None,
                supports_reasoning: false,
                context_length,
            },
            item.gguf,
            hardware,
        );
        repo.upsert_model(&model).await.map_err(|e| e.to_string())?;
        offload_plans.insert(model.id, plan);
        imported += 1;
    }
    if imported > 0 {
        let _ = repo.save_setting(OFFLOAD_KEY, offload_plans).await;
    }

    Ok(FolderScanReport {
        imported,
        skipped_duplicates: outcome.skipped_duplicates,
        skipped_invalid: outcome.skipped_invalid,
    })
}

fn collect_existing_locations(locations: &[String]) -> HashSet<String> {
    let mut set = HashSet::new();
    for loc in locations {
        set.insert(loc.clone());
        if let Ok(canon) = std::fs::canonicalize(loc) {
            set.insert(canon.to_string_lossy().into_owned());
        }
    }
    set
}

fn walk_and_parse_ggufs(
    root: &Path,
    existing_locations: &HashSet<String>,
) -> Result<RawScanOutcome, String> {
    let root_meta = std::fs::symlink_metadata(root)
        .map_err(|e| format!("Cannot access folder '{}': {e}", root.display()))?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Err(format!(
            "Selected path is not a regular directory: {}",
            root.display()
        ));
    }

    let mut stack = vec![(root.to_path_buf(), 0_usize)];
    let mut visited_entries = 0_usize;
    let mut seen_paths = existing_locations.clone();
    let mut outcome = RawScanOutcome {
        discovered: Vec::new(),
        skipped_duplicates: 0,
        skipped_invalid: 0,
    };

    while let Some((dir, depth)) = stack.pop() {
        let Ok(read_dir) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> =
            read_dir.filter_map(Result::ok).map(|e| e.path()).collect();
        children.sort();
        for path in children {
            visited_entries += 1;
            if visited_entries > MAX_SCAN_ENTRIES {
                return Ok(outcome);
            }
            inspect_walk_entry(path, depth, &mut stack, &mut seen_paths, &mut outcome);
        }
    }
    Ok(outcome)
}

fn inspect_walk_entry(
    path: PathBuf,
    depth: usize,
    stack: &mut Vec<(PathBuf, usize)>,
    seen_paths: &mut HashSet<String>,
    outcome: &mut RawScanOutcome,
) {
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return;
    };
    if meta.file_type().is_symlink() {
        return;
    }
    if meta.is_dir() {
        if depth < MAX_SCAN_DEPTH {
            stack.push((path, depth + 1));
        }
        return;
    }
    if meta.is_file() && is_candidate_chat_gguf(&path) {
        classify_candidate_file(
            path,
            seen_paths,
            &mut outcome.discovered,
            &mut outcome.skipped_duplicates,
            &mut outcome.skipped_invalid,
        );
    }
}

fn classify_candidate_file(
    path: PathBuf,
    seen_paths: &mut HashSet<String>,
    discovered: &mut Vec<DiscoveredGguf>,
    skipped_duplicates: &mut usize,
    skipped_invalid: &mut usize,
) {
    let raw_key = path.to_string_lossy().into_owned();
    let canon_key = std::fs::canonicalize(&path)
        .ok()
        .map(|p| p.to_string_lossy().into_owned());
    if seen_paths.contains(&raw_key) || canon_key.as_deref().is_some_and(|k| seen_paths.contains(k))
    {
        *skipped_duplicates += 1;
        return;
    }
    match parse_gguf_file(&path) {
        Ok(gguf) => {
            seen_paths.insert(raw_key);
            if let Some(canon) = canon_key {
                seen_paths.insert(canon);
            }
            discovered.push(DiscoveredGguf { path, gguf });
        }
        Err(_) => {
            *skipped_invalid += 1;
        }
    }
}

fn is_candidate_chat_gguf(path: &Path) -> bool {
    let is_gguf = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("gguf"));
    if !is_gguf {
        return false;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    if lower.contains("mmproj") || lower.starts_with("ggml-vocab") {
        return false;
    }
    if let Some((_, shard_idx, _)) = parse_shard_filename(name)
        && shard_idx > 1
    {
        return false;
    }
    true
}

fn allocate_unique_model_id(path: &Path, existing_ids: &mut HashSet<String>) -> String {
    let base = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("local-gguf")
        .to_owned();
    if existing_ids.insert(base.clone()) {
        return base;
    }
    if let Some(parent) = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .filter(|s| !s.trim().is_empty())
    {
        let scoped = format!("{parent}/{base}");
        if existing_ids.insert(scoped.clone()) {
            return scoped;
        }
    }
    for n in 2_u32..=9999 {
        let candidate = format!("{base}-{n}");
        if existing_ids.insert(candidate.clone()) {
            return candidate;
        }
    }
    base
}

impl CoordinatorWorker {
    pub(crate) async fn scan_models_folder(
        &mut self,
        root_dir: String,
        context_length: u32,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let report = scan_and_import_folder(
            &self.repo,
            &mut self.offload_plans,
            self.hardware.as_ref(),
            Path::new(&root_dir),
            context_length,
        )
        .await?;
        self.sync_shared_offloads();
        let notice = format_scan_notice(&report);
        self.emit_models_updated(Some(notice), output).await
    }
}

fn format_scan_notice(report: &FolderScanReport) -> String {
    let noun = if report.imported == 1 {
        "model"
    } else {
        "models"
    };
    if report.imported > 0 && report.skipped_duplicates > 0 {
        format!(
            "Imported {} {noun} ({} already registered).",
            report.imported, report.skipped_duplicates
        )
    } else if report.imported > 0 {
        format!("Imported {} {noun}.", report.imported)
    } else if report.skipped_duplicates > 0 {
        format!(
            "No new models found ({} already registered).",
            report.skipped_duplicates
        )
    } else {
        "No valid GGUF models found in folder.".to_owned()
    }
}
