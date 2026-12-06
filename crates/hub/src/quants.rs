use std::collections::BTreeMap;

use yali_core::{
    FitVerdict, HardwareProfile, QuantFile, QuantOption, is_valid_sha256_hex,
    validate_relative_filename,
};
use yali_hardware::{QuantFitInput, inspect_quant_fit};

use crate::parser::RawHfSibling;

const KNOWN_QUANTS: &[&str] = &[
    "Q4_K_XL", "Q5_K_XL", "Q6_K_XL", "Q3_K_XL", "Q2_K_XL", "IQ3_XXS", "IQ2_XXS", "Q4_K_M",
    "Q4_K_S", "Q5_K_M", "Q5_K_S", "Q6_K_L", "Q3_K_L", "Q3_K_M", "Q3_K_S", "Q2_K_L", "Q2_K_S",
    "IQ4_XS", "IQ4_NL", "IQ3_XS", "IQ2_XS", "IQ3_M", "IQ3_S", "IQ2_M", "IQ2_S", "IQ1_M", "IQ1_S",
    "TQ2_0", "TQ1_0", "Q8_0", "Q6_K", "Q5_1", "Q5_0", "Q4_1", "Q4_0", "Q2_K", "BF16", "FP16",
    "FP32", "F16", "F32",
];

#[derive(Clone, Copy)]
pub(crate) struct RepoScoringMeta<'a> {
    pub is_vision: bool,
    pub architecture: Option<&'a str>,
    pub parameter_count: Option<u64>,
    pub context_length: Option<u32>,
    pub hardware: Option<&'a HardwareProfile>,
}

pub(crate) fn group_quant_options(
    siblings: &[RawHfSibling],
    meta: RepoScoringMeta<'_>,
) -> Vec<QuantOption> {
    let mut mmproj_candidates = Vec::new();
    let mut shard_groups: BTreeMap<String, (u32, Vec<(u32, QuantFile)>)> = BTreeMap::new();
    let mut standalone = Vec::new();

    for sib in siblings {
        let Some(qfile) = sibling_to_quant_file(sib) else {
            continue;
        };
        if is_mmproj_filename(&qfile.filename) {
            mmproj_candidates.push(qfile);
        } else if let Some((group_stem, idx, total)) = parse_shard_filename(&qfile.filename) {
            let entry = shard_groups
                .entry(group_stem.to_owned())
                .or_insert_with(|| (total, Vec::new()));
            if entry.0 == total {
                entry.1.push((idx, qfile));
            }
        } else {
            standalone.push(qfile);
        }
    }

    let companion_mmproj = if meta.is_vision || !mmproj_candidates.is_empty() {
        select_best_mmproj(mmproj_candidates)
    } else {
        None
    };

    let mut raw_groups: Vec<(String, Vec<QuantFile>)> = Vec::new();
    for file in standalone {
        let stem = strip_gguf_ext(&file.filename);
        raw_groups.push((extract_quant_label(stem), vec![file]));
    }
    for (group_stem, (total, indexed)) in shard_groups {
        if let Some(files) = collect_complete_shards(total, indexed) {
            raw_groups.push((extract_quant_label(&group_stem), files));
        }
    }

    build_scored_options(raw_groups, companion_mmproj.as_ref(), meta)
}

fn collect_complete_shards(
    total: u32,
    mut indexed: Vec<(u32, QuantFile)>,
) -> Option<Vec<QuantFile>> {
    indexed.sort_by_key(|(idx, _)| *idx);
    indexed.dedup_by_key(|(idx, _)| *idx);
    let expected_len = usize::try_from(total).ok()?;
    if indexed.len() != expected_len {
        return None;
    }
    if !indexed
        .iter()
        .enumerate()
        .all(|(pos, (idx, _))| usize::try_from(*idx) == Ok(pos + 1))
    {
        return None;
    }
    Some(indexed.into_iter().map(|(_, f)| f).collect())
}

fn build_scored_options(
    raw_groups: Vec<(String, Vec<QuantFile>)>,
    mmproj: Option<&QuantFile>,
    meta: RepoScoringMeta<'_>,
) -> Vec<QuantOption> {
    let mut label_counts: BTreeMap<String, usize> = BTreeMap::new();
    for (label, _) in &raw_groups {
        *label_counts.entry(label.clone()).or_insert(0) += 1;
    }

    let mut options: Vec<QuantOption> = raw_groups
        .into_iter()
        .map(|(base_label, files)| {
            let quant_label = if label_counts.get(&base_label).copied().unwrap_or(0) > 1 {
                disambiguate_label(&base_label, &files[0].filename)
            } else {
                base_label
            };
            score_single_group(quant_label, files, mmproj, meta)
        })
        .collect();

    options.sort_by(|a, b| {
        a.total_bytes
            .cmp(&b.total_bytes)
            .then_with(|| a.quant_label.cmp(&b.quant_label))
    });
    options
}

fn score_single_group(
    quant_label: String,
    files: Vec<QuantFile>,
    mmproj: Option<&QuantFile>,
    meta: RepoScoringMeta<'_>,
) -> QuantOption {
    let weight_bytes = files
        .iter()
        .fold(0_u64, |acc, f| acc.saturating_add(f.size_bytes));
    let mmproj_bytes = mmproj.map_or(0, |m| m.size_bytes);
    let total_bytes = weight_bytes.saturating_add(mmproj_bytes);

    let mut sha256_hashes = BTreeMap::new();
    for f in files.iter().chain(mmproj) {
        if let Some(h) = &f.sha256 {
            sha256_hashes.insert(f.filename.clone(), h.clone());
        }
    }

    let (fit_verdict, estimated_vram_bytes) = meta
        .hardware
        .and_then(|hw| {
            inspect_quant_fit(
                hw,
                QuantFitInput {
                    weight_bytes,
                    mmproj_bytes,
                    quant_label: &quant_label,
                    architecture: meta.architecture,
                    parameter_count: meta.parameter_count,
                    context_length: meta.context_length,
                },
            )
            .ok()
        })
        .unwrap_or((FitVerdict::FitsInSystemRam, 0));

    QuantOption {
        quant_label,
        primary_and_shard_files: files,
        mmproj_file: mmproj.cloned(),
        total_bytes,
        sha256_hashes,
        fit_verdict,
        estimated_vram_bytes,
    }
}

pub(crate) fn sibling_to_quant_file(sib: &RawHfSibling) -> Option<QuantFile> {
    if !is_gguf(&sib.rfilename) || is_vocab_only(&sib.rfilename) {
        return None;
    }
    if validate_relative_filename(&sib.rfilename).is_err() {
        return None;
    }
    let size_bytes = sib
        .lfs
        .as_ref()
        .and_then(|l| l.size)
        .or(sib.size)
        .filter(|&s| s > 0)?;
    let sha256 = sib.lfs.as_ref().and_then(|l| {
        l.sha256
            .as_deref()
            .and_then(normalize_sha256)
            .or_else(|| l.oid.as_deref().and_then(normalize_sha256))
    });
    Some(QuantFile {
        filename: sib.rfilename.clone(),
        size_bytes,
        sha256,
    })
}

fn normalize_sha256(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))
        .unwrap_or(trimmed);
    let lower = stripped.to_ascii_lowercase();
    is_valid_sha256_hex(&lower).then_some(lower)
}

pub fn parse_shard_filename(filename: &str) -> Option<(&str, u32, u32)> {
    let without_ext = strip_gguf_ext_checked(filename)?;
    let (before_of, total_str) = without_ext.rsplit_once("-of-")?;
    let (stem, idx_str) = before_of.rsplit_once('-')?;
    if stem.is_empty()
        || idx_str.is_empty()
        || total_str.is_empty()
        || idx_str.len() > 6
        || total_str.len() > 6
        || !idx_str.bytes().all(|b| b.is_ascii_digit())
        || !total_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let idx: u32 = idx_str.parse().ok()?;
    let total: u32 = total_str.parse().ok()?;
    if total == 0 || idx == 0 || idx > total {
        return None;
    }
    Some((stem, idx, total))
}

pub fn extract_quant_label(stem: &str) -> String {
    let tokens: Vec<String> = stem
        .split(['-', '.', '/'])
        .filter(|t| !t.is_empty())
        .map(str::to_ascii_uppercase)
        .collect();
    for (idx, tok) in tokens.iter().enumerate().rev() {
        if KNOWN_QUANTS.contains(&tok.as_str()) {
            if idx > 0 && tokens[idx - 1] == "UD" {
                return format!("UD-{tok}");
            }
            return tok.clone();
        }
    }
    let upper = stem.to_ascii_uppercase();
    for candidate in KNOWN_QUANTS {
        if upper.contains(candidate) {
            return (*candidate).to_owned();
        }
    }
    tokens.last().cloned().unwrap_or_else(|| "GGUF".to_owned())
}

fn select_best_mmproj(mut candidates: Vec<QuantFile>) -> Option<QuantFile> {
    candidates.sort_by(|a, b| {
        mmproj_priority(&a.filename)
            .cmp(&mmproj_priority(&b.filename))
            .then_with(|| a.filename.cmp(&b.filename))
    });
    candidates.into_iter().next()
}

fn mmproj_priority(filename: &str) -> u8 {
    let lower = filename.to_ascii_lowercase();
    if lower.contains("f16") && !lower.contains("bf16") {
        0
    } else if lower.contains("bf16") {
        1
    } else if lower.contains("q8") {
        2
    } else if lower.contains("f32") {
        3
    } else {
        4
    }
}

fn disambiguate_label(base: &str, filename: &str) -> String {
    if let Some((folder, _)) = filename.split_once('/') {
        return format!("{base} ({folder})");
    }
    format!("{base} ({})", strip_gguf_ext(filename))
}

pub(crate) fn is_gguf(name: &str) -> bool {
    strip_gguf_ext_checked(name).is_some()
}

fn strip_gguf_ext(name: &str) -> &str {
    strip_gguf_ext_checked(name).unwrap_or(name)
}

fn strip_gguf_ext_checked(name: &str) -> Option<&str> {
    let bytes = name.as_bytes();
    if bytes.len() > 5 && bytes[bytes.len() - 5..].eq_ignore_ascii_case(b".gguf") {
        Some(&name[..bytes.len() - 5])
    } else {
        None
    }
}

pub(crate) fn is_mmproj_filename(name: &str) -> bool {
    let base = name.rsplit('/').next().unwrap_or(name);
    base.to_ascii_lowercase().contains("mmproj")
}

fn is_vocab_only(name: &str) -> bool {
    let base = name.rsplit('/').next().unwrap_or(name);
    base.to_ascii_lowercase().starts_with("ggml-vocab")
}
