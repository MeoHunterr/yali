use std::io::Read;

use yali_core::CoreError;

use crate::HardwareResult;
pub(crate) use crate::gguf_kv::RawGgufFields;
use crate::gguf_kv::{read_kv_entry, validate_tensor_table};

const GGUF_MAGIC: [u8; 4] = *b"GGUF";
const MAX_HEADER_BYTES: u64 = 64 * 1024 * 1024;
const MAX_TENSOR_COUNT: u64 = 1_000_000;
const MAX_KV_COUNT: u64 = 65_536;
pub(crate) const MAX_KEY_BYTES: u64 = 4_096;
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

pub(crate) fn read_gguf_fields<R: Read>(
    reader: R,
    file_size_bytes: u64,
    validate_tensors: bool,
) -> HardwareResult<RawGgufFields> {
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
        read_kv_entry(&mut stream, &mut raw)?;
    }

    if validate_tensors && tensor_count > 0 {
        validate_tensor_table(&mut stream, tensor_count, raw.alignment, file_size_bytes)?;
    }

    Ok(raw)
}

pub(crate) struct BoundedGgufReader<R> {
    inner: R,
    bytes_read: u64,
}

impl<R: Read> BoundedGgufReader<R> {
    pub(crate) const fn bytes_read(&self) -> u64 {
        self.bytes_read
    }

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

    pub(crate) fn read_u32(&mut self) -> HardwareResult<u32> {
        let mut buf = [0_u8; 4];
        self.read_exact_checked(&mut buf)?;
        Ok(u32::from_le_bytes(buf))
    }

    pub(crate) fn read_u64(&mut self) -> HardwareResult<u64> {
        let mut buf = [0_u8; 8];
        self.read_exact_checked(&mut buf)?;
        Ok(u64::from_le_bytes(buf))
    }

    pub(crate) fn read_bool(&mut self, value_type: u32, key: &str) -> HardwareResult<bool> {
        if value_type != GGUF_TYPE_BOOL {
            return Err(CoreError::Validation(format!(
                "expected bool gguf type for {key}, found type {value_type}"
            )));
        }
        let mut b = [0_u8; 1];
        self.read_exact_checked(&mut b)?;
        Ok(b[0] != 0)
    }

    pub(crate) fn read_string(&mut self, max_bytes: u64) -> HardwareResult<String> {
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

    pub(crate) fn read_typed_string(
        &mut self,
        value_type: u32,
        key: &str,
    ) -> HardwareResult<String> {
        if value_type != GGUF_TYPE_STRING {
            return Err(CoreError::Validation(format!(
                "{key} must have string type"
            )));
        }
        self.read_string(MAX_STRING_BYTES)
    }

    pub(crate) fn read_u32_scalar_or_avg_array(
        &mut self,
        value_type: u32,
        key: &str,
    ) -> HardwareResult<Option<u32>> {
        if value_type != GGUF_TYPE_ARRAY {
            return Ok(Some(self.read_u32_coerced(value_type, key)?));
        }
        let elem_type = self.read_u32()?;
        let len = self.read_u64()?;
        if len > MAX_ARRAY_LEN {
            return Err(CoreError::Validation(format!(
                "gguf array length {len} exceeds limit {MAX_ARRAY_LEN}"
            )));
        }
        if len == 0 {
            return Ok(None);
        }
        let mut sum = 0_u128;
        let mut count = 0_u128;
        for _ in 0..len {
            let v = self.read_u64_coerced(elem_type, key)?;
            sum = sum.saturating_add(u128::from(v));
            count += 1;
        }
        let avg = (sum.div_ceil(count)).min(u128::from(u32::MAX)) as u32;
        Ok(Some(avg))
    }

    pub(crate) fn read_u32_coerced(&mut self, value_type: u32, key: &str) -> HardwareResult<u32> {
        let val = self.read_u64_coerced(value_type, key)?;
        u32::try_from(val)
            .map_err(|_| CoreError::Validation(format!("gguf integer overflow for {key}: {val}")))
    }

    pub(crate) fn read_u64_coerced(&mut self, value_type: u32, key: &str) -> HardwareResult<u64> {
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

    pub(crate) fn skip_value(&mut self, value_type: u32, depth: u8) -> HardwareResult<()> {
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
