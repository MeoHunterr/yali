use std::io::Read;

use yali_core::CoreError;

use crate::HardwareResult;
use crate::gguf_reader::{BoundedGgufReader, MAX_KEY_BYTES};
use crate::gguf_types::compute_tensor_byte_size;

const MAX_TENSOR_DIMS: u32 = 8;
const DEFAULT_GGUF_ALIGNMENT: u64 = 32;

#[derive(Default)]
pub(crate) struct RawGgufFields {
    pub architecture: Option<String>,
    pub general_type: Option<String>,
    pub file_type: Option<u32>,
    pub parameter_count: Option<u64>,
    pub alignment: Option<u64>,
    pub block_counts: Vec<(String, u32)>,
    pub context_lengths: Vec<(String, u32)>,
    pub embedding_lengths: Vec<(String, u32)>,
    pub head_counts: Vec<(String, u32)>,
    pub head_counts_kv: Vec<(String, u32)>,
    pub key_lengths: Vec<(String, u32)>,
    pub value_lengths: Vec<(String, u32)>,
    pub clip_has_vision_encoder: Option<bool>,
    pub clip_has_audio_encoder: Option<bool>,
    pub clip_projector_type: Option<String>,
    pub clip_vision_projector_type: Option<String>,
    pub clip_audio_projector_type: Option<String>,
    pub saw_clip_vision_keys: bool,
    pub saw_clip_audio_keys: bool,
}

pub(crate) fn read_kv_entry<R: Read>(
    stream: &mut BoundedGgufReader<R>,
    raw: &mut RawGgufFields,
) -> HardwareResult<()> {
    let key = stream.read_string(MAX_KEY_BYTES)?;
    let value_type = stream.read_u32()?;

    if key.starts_with("clip.vision.") {
        raw.saw_clip_vision_keys = true;
    } else if key.starts_with("clip.audio.") {
        raw.saw_clip_audio_keys = true;
    }

    match key.as_str() {
        "general.architecture" => {
            raw.architecture = Some(stream.read_typed_string(value_type, &key)?);
        }
        "general.type" => {
            raw.general_type = Some(stream.read_typed_string(value_type, &key)?);
        }
        "general.file_type" => {
            raw.file_type = Some(stream.read_u32_coerced(value_type, &key)?);
        }
        "general.parameter_count" => {
            raw.parameter_count = Some(stream.read_u64_coerced(value_type, &key)?);
        }
        "general.alignment" => {
            raw.alignment = Some(stream.read_u64_coerced(value_type, &key)?);
        }
        "clip.has_vision_encoder" => {
            raw.clip_has_vision_encoder = Some(stream.read_bool(value_type, &key)?);
        }
        "clip.has_audio_encoder" => {
            raw.clip_has_audio_encoder = Some(stream.read_bool(value_type, &key)?);
        }
        "clip.projector_type" => {
            raw.clip_projector_type = Some(stream.read_typed_string(value_type, &key)?);
        }
        "clip.vision.projector_type" => {
            raw.clip_vision_projector_type = Some(stream.read_typed_string(value_type, &key)?);
        }
        "clip.audio.projector_type" => {
            raw.clip_audio_projector_type = Some(stream.read_typed_string(value_type, &key)?);
        }
        _ => read_arch_kv_entry(stream, key, value_type, raw)?,
    }
    Ok(())
}

fn read_arch_kv_entry<R: Read>(
    stream: &mut BoundedGgufReader<R>,
    key: String,
    value_type: u32,
    raw: &mut RawGgufFields,
) -> HardwareResult<()> {
    if key.ends_with(".block_count") {
        let val = stream.read_u32_coerced(value_type, &key)?;
        raw.block_counts.push((key, val));
    } else if key.ends_with(".context_length") {
        let val = stream.read_u32_coerced(value_type, &key)?;
        raw.context_lengths.push((key, val));
    } else if key.ends_with(".embedding_length") {
        let val = stream.read_u32_coerced(value_type, &key)?;
        raw.embedding_lengths.push((key, val));
    } else if key.ends_with(".attention.head_count") {
        if let Some(val) = stream.read_u32_scalar_or_avg_array(value_type, &key)? {
            raw.head_counts.push((key, val));
        }
    } else if key.ends_with(".attention.head_count_kv") {
        if let Some(val) = stream.read_u32_scalar_or_avg_array(value_type, &key)? {
            raw.head_counts_kv.push((key, val));
        }
    } else if key.ends_with(".attention.key_length") {
        let val = stream.read_u32_coerced(value_type, &key)?;
        raw.key_lengths.push((key, val));
    } else if key.ends_with(".attention.value_length") {
        let val = stream.read_u32_coerced(value_type, &key)?;
        raw.value_lengths.push((key, val));
    } else {
        stream.skip_value(value_type, 0)?;
    }
    Ok(())
}

pub(crate) fn validate_tensor_table<R: Read>(
    stream: &mut BoundedGgufReader<R>,
    tensor_count: u64,
    raw_alignment: Option<u64>,
    file_size_bytes: u64,
) -> HardwareResult<()> {
    let mut max_end_offset = 0_u64;
    for _ in 0..tensor_count {
        let _name = stream.read_string(MAX_KEY_BYTES)?;
        let n_dims = stream.read_u32()?;
        if n_dims == 0 || n_dims > MAX_TENSOR_DIMS {
            return Err(CoreError::Validation(format!(
                "invalid gguf tensor rank {n_dims}"
            )));
        }
        let mut dims = Vec::with_capacity(usize::try_from(n_dims).unwrap_or(0));
        for _ in 0..n_dims {
            dims.push(stream.read_u64()?);
        }
        let ggml_type = stream.read_u32()?;
        let offset = stream.read_u64()?;
        let tensor_bytes = compute_tensor_byte_size(&dims, ggml_type).unwrap_or(1);
        let end_offset = offset
            .checked_add(tensor_bytes)
            .ok_or_else(|| CoreError::Validation("gguf tensor offset overflow".to_owned()))?;
        if end_offset > max_end_offset {
            max_end_offset = end_offset;
        }
    }
    let alignment = raw_alignment
        .filter(|&a| a > 0 && a.is_power_of_two())
        .unwrap_or(DEFAULT_GGUF_ALIGNMENT);
    let data_start = align_up(stream.bytes_read(), alignment)
        .ok_or_else(|| CoreError::Validation("gguf tensor data alignment overflow".to_owned()))?;
    let required_bytes = data_start
        .checked_add(max_end_offset)
        .ok_or_else(|| CoreError::Validation("gguf tensor payload size overflow".to_owned()))?;
    if required_bytes > file_size_bytes {
        return Err(CoreError::Validation(format!(
            "truncated or corrupt GGUF file: tensor table requires at least {required_bytes} bytes, but file is only {file_size_bytes} bytes"
        )));
    }
    Ok(())
}

fn align_up(offset: u64, alignment: u64) -> Option<u64> {
    let rem = offset % alignment;
    if rem == 0 {
        Some(offset)
    } else {
        offset.checked_add(alignment - rem)
    }
}
