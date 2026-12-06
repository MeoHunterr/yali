use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use yali_core::{CoreError, GgufMetadata};

use crate::HardwareResult;
use crate::gguf_reader::{RawGgufFields, read_gguf_fields};
use crate::gguf_types::describe_file_type;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MmprojMetadata {
    pub architecture: String,
    pub general_type: Option<String>,
    pub has_vision_encoder: bool,
    pub has_audio_encoder: bool,
    pub projector_type: Option<String>,
    pub file_size_bytes: u64,
}

impl MmprojMetadata {
    pub const fn is_vision_projector(&self) -> bool {
        self.has_vision_encoder
    }

    pub const fn is_audio_only(&self) -> bool {
        self.has_audio_encoder && !self.has_vision_encoder
    }
}

pub fn parse_gguf_file(path: &Path) -> HardwareResult<GgufMetadata> {
    let (file, single_file_bytes) = open_gguf_file(path)?;
    let raw = read_gguf_fields(BufReader::new(file), single_file_bytes, true)?;
    let total_weight_bytes = aggregate_companion_shard_bytes(path, single_file_bytes);
    build_gguf_metadata(raw, total_weight_bytes)
}

pub fn parse_gguf_header<R: Read>(reader: R, file_size_bytes: u64) -> HardwareResult<GgufMetadata> {
    if file_size_bytes == 0 {
        return Err(CoreError::Validation(
            "gguf file_size_bytes must be greater than zero".to_owned(),
        ));
    }
    let raw = read_gguf_fields(reader, file_size_bytes, true)?;
    build_gguf_metadata(raw, file_size_bytes)
}

pub fn inspect_mmproj_file(path: &Path) -> HardwareResult<MmprojMetadata> {
    let (file, file_size_bytes) = open_gguf_file(path)?;
    inspect_mmproj_header(BufReader::new(file), file_size_bytes)
}

pub fn inspect_mmproj_header<R: Read>(
    reader: R,
    file_size_bytes: u64,
) -> HardwareResult<MmprojMetadata> {
    if file_size_bytes == 0 {
        return Err(CoreError::Validation(
            "gguf file_size_bytes must be greater than zero".to_owned(),
        ));
    }
    let raw = read_gguf_fields(reader, file_size_bytes, true)?;
    build_mmproj_metadata(raw, file_size_bytes)
}

fn open_gguf_file(path: &Path) -> HardwareResult<(File, u64)> {
    let file = File::open(path).map_err(|err| {
        CoreError::Hardware(format!(
            "failed to open gguf file {}: {err}",
            path.display()
        ))
    })?;
    let file_size_bytes = file
        .metadata()
        .map_err(|err| {
            CoreError::Hardware(format!(
                "failed to stat gguf file {}: {err}",
                path.display()
            ))
        })?
        .len();
    if file_size_bytes == 0 {
        return Err(CoreError::Validation(
            "gguf file_size_bytes must be greater than zero".to_owned(),
        ));
    }
    Ok((file, file_size_bytes))
}

fn build_gguf_metadata(raw: RawGgufFields, file_size_bytes: u64) -> HardwareResult<GgufMetadata> {
    let architecture = raw
        .architecture
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| {
            CoreError::Validation("missing general.architecture in gguf metadata".to_owned())
        })?;

    if is_mmproj_fields(&raw, &architecture) {
        let has_vision = resolve_has_vision_encoder(&raw);
        let has_audio = resolve_has_audio_encoder(&raw);
        let detail = if has_audio && !has_vision {
            "This GGUF file is an Audio/ASR multimodal projector (mmproj), not a standalone chat model. Attach it as a companion projector to its matching base model instead."
        } else {
            "This GGUF file is a multimodal projector (mmproj), not a standalone chat model. Register the base model GGUF and attach this file as its companion mmproj instead."
        };
        return Err(CoreError::Validation(detail.to_owned()));
    }

    let block_key = format!("{architecture}.block_count");
    let block_count = find_arch_u32(&raw.block_counts, &block_key)
        .ok_or_else(|| CoreError::Validation(format!("missing {block_key} in gguf metadata")))?;

    let ctx_key = format!("{architecture}.context_length");
    let context_length = find_arch_u32(&raw.context_lengths, &ctx_key)
        .ok_or_else(|| CoreError::Validation(format!("missing {ctx_key} in gguf metadata")))?;

    let file_type = raw.file_type.ok_or_else(|| {
        CoreError::Validation("missing general.file_type in gguf metadata".to_owned())
    })?;
    let (quantization, bpw_x100) = describe_file_type(file_type);

    // Standard GGUF headers often omit an explicit parameter count; approximate from
    // `file_size_bytes * 8 / bits_per_weight` when `general.parameter_count` is absent.
    let parameter_count = raw.parameter_count.filter(|&c| c > 0).unwrap_or_else(|| {
        let estimated = (u128::from(file_size_bytes) * 800) / u128::from(bpw_x100);
        u64::try_from(estimated).unwrap_or(u64::MAX).max(1)
    });

    let (kv_head_count, kv_key_length, kv_value_length) =
        resolve_kv_dimensions(&raw, &architecture);

    let metadata = GgufMetadata {
        architecture,
        parameter_count,
        quantization,
        block_count,
        context_length,
        file_size_bytes,
        kv_head_count,
        kv_key_length,
        kv_value_length,
    };
    metadata.validate()?;
    Ok(metadata)
}

fn build_mmproj_metadata(
    raw: RawGgufFields,
    file_size_bytes: u64,
) -> HardwareResult<MmprojMetadata> {
    let architecture = raw
        .architecture
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| {
            CoreError::Validation("missing general.architecture in gguf metadata".to_owned())
        })?;
    if !is_mmproj_fields(&raw, &architecture) {
        return Err(CoreError::Validation(format!(
            "gguf file has architecture '{architecture}' and is not an mmproj projector"
        )));
    }
    let has_vision_encoder = resolve_has_vision_encoder(&raw);
    let has_audio_encoder = resolve_has_audio_encoder(&raw);
    let projector_type = raw
        .clip_projector_type
        .or(raw.clip_vision_projector_type)
        .or(raw.clip_audio_projector_type);
    Ok(MmprojMetadata {
        architecture,
        general_type: raw.general_type,
        has_vision_encoder,
        has_audio_encoder,
        projector_type,
        file_size_bytes,
    })
}

fn is_mmproj_fields(raw: &RawGgufFields, architecture: &str) -> bool {
    raw.general_type
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case("mmproj"))
        || architecture.eq_ignore_ascii_case("clip")
        || raw.clip_has_vision_encoder.is_some()
        || raw.clip_has_audio_encoder.is_some()
}

fn resolve_has_vision_encoder(raw: &RawGgufFields) -> bool {
    raw.clip_has_vision_encoder
        .unwrap_or(raw.saw_clip_vision_keys && !raw.clip_has_audio_encoder.unwrap_or(false))
}

fn resolve_has_audio_encoder(raw: &RawGgufFields) -> bool {
    raw.clip_has_audio_encoder
        .unwrap_or(raw.saw_clip_audio_keys)
}

fn resolve_kv_dimensions(
    raw: &RawGgufFields,
    architecture: &str,
) -> (Option<u32>, Option<u32>, Option<u32>) {
    let head_count = find_arch_u32(
        &raw.head_counts,
        &format!("{architecture}.attention.head_count"),
    )
    .filter(|&v| v > 0);
    let kv_head_count = find_arch_u32(
        &raw.head_counts_kv,
        &format!("{architecture}.attention.head_count_kv"),
    )
    .filter(|&v| v > 0)
    .or(head_count);
    let emb = find_arch_u32(
        &raw.embedding_lengths,
        &format!("{architecture}.embedding_length"),
    )
    .filter(|&v| v > 0);
    let fallback_head_dim = emb.zip(head_count).map(|(e, h)| e / h).filter(|&v| v > 0);
    let kv_key_length = find_arch_u32(
        &raw.key_lengths,
        &format!("{architecture}.attention.key_length"),
    )
    .filter(|&v| v > 0)
    .or(fallback_head_dim);
    let kv_value_length = find_arch_u32(
        &raw.value_lengths,
        &format!("{architecture}.attention.value_length"),
    )
    .filter(|&v| v > 0)
    .or(kv_key_length)
    .or(fallback_head_dim);
    (kv_head_count, kv_key_length, kv_value_length)
}

fn find_arch_u32(entries: &[(String, u32)], preferred_key: &str) -> Option<u32> {
    entries
        .iter()
        .find(|(k, _)| k == preferred_key)
        .or_else(|| entries.first())
        .map(|(_, v)| *v)
}

pub fn aggregate_companion_shard_bytes(path: &Path, single_file_bytes: u64) -> u64 {
    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
        return single_file_bytes;
    };
    let Some((prefix, idx_width, total_str, total)) = parse_shard_parts(file_name) else {
        return single_file_bytes;
    };
    let Some(parent) = path.parent() else {
        return single_file_bytes;
    };
    let mut sum = 0_u64;
    for shard_idx in 1..=total {
        let candidate_name = format!("{prefix}-{shard_idx:0idx_width$}-of-{total_str}.gguf");
        let candidate_path = parent.join(candidate_name);
        if let Ok(meta) = std::fs::metadata(&candidate_path)
            && meta.is_file()
        {
            sum = sum.saturating_add(meta.len());
        }
    }
    sum.max(single_file_bytes)
}

fn parse_shard_parts(filename: &str) -> Option<(&str, usize, &str, u32)> {
    let bytes = filename.as_bytes();
    if bytes.len() <= 5 || !bytes[bytes.len() - 5..].eq_ignore_ascii_case(b".gguf") {
        return None;
    }
    let stem = &filename[..bytes.len() - 5];
    let (before_of, total_str) = stem.rsplit_once("-of-")?;
    let (prefix, idx_str) = before_of.rsplit_once('-')?;
    if prefix.is_empty()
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
    if total <= 1 || idx == 0 || idx > total {
        return None;
    }
    Some((prefix, idx_str.len(), total_str, total))
}
