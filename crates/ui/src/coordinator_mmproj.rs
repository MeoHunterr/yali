use std::path::{Path, PathBuf};

use yali_hardware::inspect_mmproj_file;

const STEM_STOP_TOKENS: &[&str] = &[
    "mmproj", "model", "gguf", "f16", "fp16", "bf16", "f32", "fp32", "q8", "q6", "q5", "q4", "q3",
    "q2", "iq4", "iq3", "iq2", "iq1", "tq1", "tq2", "ud", "k", "m", "s", "l", "xs", "xxs", "xl",
    "nl", "0", "1", "qat", "imatrix",
];

#[derive(Debug, Clone)]
pub(crate) struct DetectedMmproj {
    pub path: String,
    pub has_vision_encoder: bool,
    pub file_size_bytes: u64,
}

pub(crate) async fn detect_companion_mmproj(
    model_path: &Path,
    explicit: Option<&str>,
) -> Result<Option<DetectedMmproj>, String> {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return inspect_explicit_mmproj(raw).await.map(Some);
    }

    let Some(parent) = model_path.parent() else {
        return Ok(None);
    };
    let Ok(mut entries) = tokio::fs::read_dir(parent).await else {
        return Ok(None);
    };

    let mut other_models = 0_usize;
    let mut candidates = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let p = entry.path();
        if p == model_path {
            continue;
        }
        let is_gguf = p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("gguf"));
        if !is_gguf || !entry.metadata().await.is_ok_and(|m| m.is_file()) {
            continue;
        }
        let is_mmproj = p
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.to_ascii_lowercase().contains("mmproj"));
        if is_mmproj {
            candidates.push(p);
        } else {
            other_models += 1;
        }
    }

    let single_model_folder = other_models == 0;
    candidates.sort();
    for candidate in candidates {
        if !single_model_folder && !mmproj_matches_model_stem(model_path, &candidate) {
            continue;
        }
        if let Some(found) = inspect_vision_candidate(&candidate).await {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

pub(crate) async fn inspect_explicit_mmproj(raw: &str) -> Result<DetectedMmproj, String> {
    let path = PathBuf::from(raw);
    let meta = tokio::fs::metadata(&path)
        .await
        .map_err(|e| format!("Companion mmproj file not found ({raw}): {e}"))?;
    if !meta.is_file() {
        return Err(format!(
            "Companion mmproj path is not a regular file: {raw}"
        ));
    }
    let path_for_parse = path.clone();
    let inspected = tokio::task::spawn_blocking(move || inspect_mmproj_file(&path_for_parse))
        .await
        .map_err(|e| format!("mmproj inspection task failed: {e}"))?
        .map_err(|e| e.to_string())?;
    Ok(DetectedMmproj {
        path: raw.to_owned(),
        has_vision_encoder: inspected.has_vision_encoder,
        file_size_bytes: inspected.file_size_bytes,
    })
}

pub(crate) async fn collect_mmproj_sizes(
    models: &[yali_core::ModelDescriptor],
) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    for model in models {
        if let Some(path) = model.mmproj_path.as_deref() {
            let bytes = mmproj_file_size_if_present(Some(path)).await;
            if bytes > 0 {
                out.push((model.id.clone(), bytes));
            }
        }
    }
    out
}

pub(crate) async fn mmproj_file_size_if_present(path: Option<&str>) -> u64 {
    let Some(raw) = path.map(str::trim).filter(|s| !s.is_empty()) else {
        return 0;
    };
    tokio::fs::metadata(raw)
        .await
        .ok()
        .filter(std::fs::Metadata::is_file)
        .map_or(0, |m| m.len())
}

async fn inspect_vision_candidate(path: &Path) -> Option<DetectedMmproj> {
    let owned = path.to_path_buf();
    let meta = tokio::task::spawn_blocking(move || inspect_mmproj_file(&owned))
        .await
        .ok()?
        .ok()?;
    meta.has_vision_encoder.then(|| DetectedMmproj {
        path: path.to_string_lossy().into_owned(),
        has_vision_encoder: true,
        file_size_bytes: meta.file_size_bytes,
    })
}

pub(crate) fn mmproj_matches_model_stem(model_path: &Path, mmproj_path: &Path) -> bool {
    let Some(model_stem) = model_path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let Some(mmproj_stem) = mmproj_path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let model_tokens = normalized_identity_tokens(model_stem);
    let mmproj_tokens = normalized_identity_tokens(mmproj_stem);
    if mmproj_tokens.is_empty() || model_tokens.is_empty() {
        return false;
    }
    model_tokens.starts_with(&mmproj_tokens)
}

fn normalized_identity_tokens(stem: &str) -> Vec<String> {
    stem.split(['-', '_', '.'])
        .map(|tok| tok.trim().to_ascii_lowercase())
        .filter(|tok| !tok.is_empty() && !STEM_STOP_TOKENS.contains(&tok.as_str()))
        .collect()
}
