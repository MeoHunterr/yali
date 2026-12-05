use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use yali_core::{CoreError, GgufMetadata};

use crate::HardwareResult;

const GGUF_MAGIC: [u8; 4] = *b"GGUF";
const MAX_HEADER_BYTES: u64 = 64 * 1024 * 1024;
const MAX_TENSOR_COUNT: u64 = 1_000_000;
const MAX_KV_COUNT: u64 = 65_536;
const MAX_KEY_BYTES: u64 = 4_096;
const MAX_STRING_BYTES: u64 = 1_048_576;
const MAX_ARRAY_LEN: u64 = 2_097_152;
const MAX_ARRAY_DEPTH: u8 = 4;

const GGUF_TYPE_UINT8: u32 = 0;
const GGUF_TYPE_INT8: u32 = 1;
const GGUF_TYPE_UINT16: u32 = 2;
const GGUF_TYPE_INT16: u32 = 3;
const GGUF_TYPE_UINT32: u32 = 4;
const GGUF_TYPE_INT32: u32 = 5;
const GGUF_TYPE_FLOAT32: u32 = 6;
const GGUF_TYPE_BOOL: u32 = 7;
const GGUF_TYPE_STRING: u32 = 8;
const GGUF_TYPE_ARRAY: u32 = 9;
const GGUF_TYPE_UINT64: u32 = 10;
const GGUF_TYPE_INT64: u32 = 11;
const GGUF_TYPE_FLOAT64: u32 = 12;

pub fn parse_gguf_file(path: &Path) -> HardwareResult<GgufMetadata> {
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
    parse_gguf_header(BufReader::new(file), file_size_bytes)
}

pub fn parse_gguf_header<R: Read>(reader: R, file_size_bytes: u64) -> HardwareResult<GgufMetadata> {
    if file_size_bytes == 0 {
        return Err(CoreError::Validation(
            "gguf file_size_bytes must be greater than zero".to_owned(),
        ));
    }

    let mut stream = BoundedGgufReader {
        inner: reader,
        bytes_read: 0,
    };

    let mut magic = [0_u8; 4];
    stream.read_exact_checked(&mut magic)?;
    if magic != GGUF_MAGIC {
        return Err(CoreError::Validation("invalid gguf magic bytes".to_owned()));
    }

    let version = stream.read_u32()?;
    if version != 2 && version != 3 {
        return Err(CoreError::Validation(format!(
            "unsupported gguf version: {version}"
        )));
    }

    let tensor_count = stream.read_u64()?;
    if tensor_count > MAX_TENSOR_COUNT {
        return Err(CoreError::Validation(format!(
            "gguf tensor_count {tensor_count} exceeds limit {MAX_TENSOR_COUNT}"
        )));
    }

    let kv_count = stream.read_u64()?;
    if kv_count > MAX_KV_COUNT {
        return Err(CoreError::Validation(format!(
            "gguf metadata_kv_count {kv_count} exceeds limit {MAX_KV_COUNT}"
        )));
    }

    let mut raw = RawGgufFields::default();
    for _ in 0..kv_count {
        stream.read_kv_entry(&mut raw)?;
    }

    build_gguf_metadata(raw, file_size_bytes)
}

#[derive(Default)]
struct RawGgufFields {
    architecture: Option<String>,
    file_type: Option<u32>,
    parameter_count: Option<u64>,
    block_counts: Vec<(String, u32)>,
    context_lengths: Vec<(String, u32)>,
}

fn build_gguf_metadata(raw: RawGgufFields, file_size_bytes: u64) -> HardwareResult<GgufMetadata> {
    let architecture = raw
        .architecture
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            CoreError::Validation("missing general.architecture in gguf metadata".to_owned())
        })?;

    let block_key = format!("{architecture}.block_count");
    let block_count = raw
        .block_counts
        .iter()
        .find(|(k, _)| k == &block_key)
        .or_else(|| raw.block_counts.first())
        .map(|(_, v)| *v)
        .ok_or_else(|| CoreError::Validation(format!("missing {block_key} in gguf metadata")))?;

    let ctx_key = format!("{architecture}.context_length");
    let context_length = raw
        .context_lengths
        .iter()
        .find(|(k, _)| k == &ctx_key)
        .or_else(|| raw.context_lengths.first())
        .map(|(_, v)| *v)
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

    let metadata = GgufMetadata {
        architecture,
        parameter_count,
        quantization,
        block_count,
        context_length,
        file_size_bytes,
    };
    metadata.validate()?;
    Ok(metadata)
}

struct BoundedGgufReader<R> {
    inner: R,
    bytes_read: u64,
}

impl<R: Read> BoundedGgufReader<R> {
    fn read_exact_checked(&mut self, buf: &mut [u8]) -> HardwareResult<()> {
        let len = u64::try_from(buf.len()).unwrap_or(u64::MAX);
        self.bytes_read = self
            .bytes_read
            .checked_add(len)
            .filter(|&total| total <= MAX_HEADER_BYTES)
            .ok_or_else(|| {
                CoreError::Validation("gguf header exceeds maximum byte budget".to_owned())
            })?;
        self.inner
            .read_exact(buf)
            .map_err(|err| CoreError::Validation(format!("truncated gguf header stream: {err}")))
    }

    fn skip_bytes(&mut self, mut remaining: u64) -> HardwareResult<()> {
        self.bytes_read = self
            .bytes_read
            .checked_add(remaining)
            .filter(|&total| total <= MAX_HEADER_BYTES)
            .ok_or_else(|| {
                CoreError::Validation("gguf header skip exceeds maximum byte budget".to_owned())
            })?;

        let mut scratch = [0_u8; 4096];
        while remaining > 0 {
            let chunk = usize::try_from(remaining.min(4096)).unwrap_or(4096);
            self.inner
                .read_exact(&mut scratch[..chunk])
                .map_err(|err| CoreError::Validation(format!("truncated gguf payload: {err}")))?;
            remaining -= u64::try_from(chunk).unwrap_or(0);
        }
        Ok(())
    }

    fn read_u32(&mut self) -> HardwareResult<u32> {
        let mut buf = [0_u8; 4];
        self.read_exact_checked(&mut buf)?;
        Ok(u32::from_le_bytes(buf))
    }

    fn read_u64(&mut self) -> HardwareResult<u64> {
        let mut buf = [0_u8; 8];
        self.read_exact_checked(&mut buf)?;
        Ok(u64::from_le_bytes(buf))
    }

    fn read_string(&mut self, max_bytes: u64) -> HardwareResult<String> {
        let len = self.read_u64()?;
        if len > max_bytes {
            return Err(CoreError::Validation(format!(
                "gguf string length {len} exceeds limit {max_bytes}"
            )));
        }
        let len_usize = usize::try_from(len)
            .map_err(|_| CoreError::Validation("gguf string length overflow".to_owned()))?;
        let mut bytes = vec![0_u8; len_usize];
        self.read_exact_checked(&mut bytes)?;
        String::from_utf8(bytes)
            .map_err(|err| CoreError::Validation(format!("invalid utf-8 in gguf string: {err}")))
    }

    fn read_kv_entry(&mut self, raw: &mut RawGgufFields) -> HardwareResult<()> {
        let key = self.read_string(MAX_KEY_BYTES)?;
        let value_type = self.read_u32()?;

        if key == "general.architecture" {
            if value_type != GGUF_TYPE_STRING {
                return Err(CoreError::Validation(
                    "general.architecture must have string type".to_owned(),
                ));
            }
            raw.architecture = Some(self.read_string(MAX_STRING_BYTES)?);
        } else if key == "general.file_type" {
            raw.file_type = Some(self.read_u32_coerced(value_type, &key)?);
        } else if key == "general.parameter_count" {
            raw.parameter_count = Some(self.read_u64_coerced(value_type, &key)?);
        } else if key.ends_with(".block_count") {
            let val = self.read_u32_coerced(value_type, &key)?;
            raw.block_counts.push((key, val));
        } else if key.ends_with(".context_length") {
            let val = self.read_u32_coerced(value_type, &key)?;
            raw.context_lengths.push((key, val));
        } else {
            self.skip_value(value_type, 0)?;
        }
        Ok(())
    }

    fn read_u32_coerced(&mut self, value_type: u32, key: &str) -> HardwareResult<u32> {
        let val = self.read_u64_coerced(value_type, key)?;
        u32::try_from(val)
            .map_err(|_| CoreError::Validation(format!("gguf integer overflow for {key}: {val}")))
    }

    fn read_u64_coerced(&mut self, value_type: u32, key: &str) -> HardwareResult<u64> {
        let signed: i128 = match value_type {
            GGUF_TYPE_UINT8 => {
                let mut b = [0_u8; 1];
                self.read_exact_checked(&mut b)?;
                i128::from(b[0])
            }
            GGUF_TYPE_INT8 => {
                let mut b = [0_u8; 1];
                self.read_exact_checked(&mut b)?;
                i128::from(i8::from_le_bytes(b))
            }
            GGUF_TYPE_UINT16 => {
                let mut b = [0_u8; 2];
                self.read_exact_checked(&mut b)?;
                i128::from(u16::from_le_bytes(b))
            }
            GGUF_TYPE_INT16 => {
                let mut b = [0_u8; 2];
                self.read_exact_checked(&mut b)?;
                i128::from(i16::from_le_bytes(b))
            }
            GGUF_TYPE_UINT32 => i128::from(self.read_u32()?),
            GGUF_TYPE_INT32 => i128::from(i32::from_le_bytes(self.read_u32()?.to_le_bytes())),
            GGUF_TYPE_UINT64 => i128::from(self.read_u64()?),
            GGUF_TYPE_INT64 => i128::from(i64::from_le_bytes(self.read_u64()?.to_le_bytes())),
            _ => {
                return Err(CoreError::Validation(format!(
                    "expected integer gguf type for {key}, found type {value_type}"
                )));
            }
        };
        u64::try_from(signed)
            .map_err(|_| CoreError::Validation(format!("negative gguf integer for {key}")))
    }

    fn skip_value(&mut self, value_type: u32, depth: u8) -> HardwareResult<()> {
        if let Some(size) = fixed_scalar_size(value_type) {
            return self.skip_bytes(size);
        }
        match value_type {
            GGUF_TYPE_STRING => {
                let len = self.read_u64()?;
                if len > MAX_STRING_BYTES {
                    return Err(CoreError::Validation(format!(
                        "gguf string length {len} exceeds limit {MAX_STRING_BYTES}"
                    )));
                }
                self.skip_bytes(len)
            }
            GGUF_TYPE_ARRAY => {
                if depth >= MAX_ARRAY_DEPTH {
                    return Err(CoreError::Validation(
                        "gguf nested array depth limit exceeded".to_owned(),
                    ));
                }
                let elem_type = self.read_u32()?;
                let len = self.read_u64()?;
                if len > MAX_ARRAY_LEN {
                    return Err(CoreError::Validation(format!(
                        "gguf array length {len} exceeds limit {MAX_ARRAY_LEN}"
                    )));
                }
                if let Some(elem_size) = fixed_scalar_size(elem_type) {
                    let total = len.checked_mul(elem_size).ok_or_else(|| {
                        CoreError::Validation("gguf array byte size overflow".to_owned())
                    })?;
                    return self.skip_bytes(total);
                }
                if elem_type != GGUF_TYPE_STRING && elem_type != GGUF_TYPE_ARRAY {
                    return Err(CoreError::Validation(format!(
                        "unknown gguf array element type: {elem_type}"
                    )));
                }
                for _ in 0..len {
                    self.skip_value(elem_type, depth + 1)?;
                }
                Ok(())
            }
            _ => Err(CoreError::Validation(format!(
                "unknown gguf metadata value type: {value_type}"
            ))),
        }
    }
}

const fn fixed_scalar_size(value_type: u32) -> Option<u64> {
    match value_type {
        GGUF_TYPE_UINT8 | GGUF_TYPE_INT8 | GGUF_TYPE_BOOL => Some(1),
        GGUF_TYPE_UINT16 | GGUF_TYPE_INT16 => Some(2),
        GGUF_TYPE_UINT32 | GGUF_TYPE_INT32 | GGUF_TYPE_FLOAT32 => Some(4),
        GGUF_TYPE_UINT64 | GGUF_TYPE_INT64 | GGUF_TYPE_FLOAT64 => Some(8),
        _ => None,
    }
}

fn describe_file_type(file_type: u32) -> (String, u32) {
    let (label, bpw_x100) = match file_type {
        0 => ("F32", 3200),
        1 => ("F16", 1600),
        2 => ("Q4_0", 450),
        3 => ("Q4_1", 500),
        4 => ("Q4_1_SOME_F16", 550),
        7 => ("Q8_0", 850),
        8 => ("Q5_0", 550),
        9 => ("Q5_1", 600),
        10 => ("Q2_K", 263),
        11 => ("Q3_K_S", 344),
        12 => ("Q3_K_M", 390),
        13 => ("Q3_K_L", 427),
        14 => ("Q4_K_S", 458),
        15 => ("Q4_K_M", 485),
        16 => ("Q5_K_S", 554),
        17 => ("Q5_K_M", 569),
        18 => ("Q6_K", 656),
        19 => ("IQ2_XXS", 206),
        20 => ("IQ2_XS", 231),
        21 => ("Q2_K_S", 250),
        22 => ("IQ3_XS", 330),
        23 => ("IQ3_XXS", 306),
        24 => ("IQ1_S", 156),
        25 => ("IQ4_NL", 450),
        26 => ("IQ3_S", 344),
        27 => ("IQ3_M", 366),
        28 => ("IQ2_S", 250),
        29 => ("IQ2_M", 270),
        30 => ("IQ4_XS", 425),
        31 => ("IQ1_M", 175),
        32 => ("BF16", 1600),
        36 => ("TQ1_0", 169),
        37 => ("TQ2_0", 206),
        other => return (format!("FTYPE_{other}"), 800),
    };
    (label.to_owned(), bpw_x100)
}
