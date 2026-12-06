use sha2::{Digest, Sha256};

pub(crate) fn build_valid_gguf_bytes(pad_to_bytes: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(pad_to_bytes);
    out.extend_from_slice(b"GGUF");
    out.extend_from_slice(&3_u32.to_le_bytes());
    out.extend_from_slice(&0_u64.to_le_bytes());
    out.extend_from_slice(&4_u64.to_le_bytes());
    push_kv_str(&mut out, "general.architecture", "qwen2");
    push_kv_u32(&mut out, "qwen2.block_count", 28);
    push_kv_u32(&mut out, "qwen2.context_length", 32768);
    push_kv_u32(&mut out, "general.file_type", 15);
    while out.len() < pad_to_bytes {
        let idx = u8::try_from(out.len() % 251).unwrap_or(0);
        out.push(idx);
    }
    out
}

pub(crate) fn build_secondary_gguf_bytes(pad_to_bytes: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(pad_to_bytes);
    out.extend_from_slice(b"GGUF");
    out.extend_from_slice(&3_u32.to_le_bytes());
    out.extend_from_slice(&2_u64.to_le_bytes());
    out.extend_from_slice(&0_u64.to_le_bytes());
    while out.len() < pad_to_bytes {
        let idx = u8::try_from((out.len() * 7) % 251).unwrap_or(0);
        out.push(idx);
    }
    out
}

fn push_kv_str(buf: &mut Vec<u8>, key: &str, val: &str) {
    buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
    buf.extend_from_slice(key.as_bytes());
    buf.extend_from_slice(&8_u32.to_le_bytes());
    buf.extend_from_slice(&(val.len() as u64).to_le_bytes());
    buf.extend_from_slice(val.as_bytes());
}

fn push_kv_u32(buf: &mut Vec<u8>, key: &str, val: u32) {
    buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
    buf.extend_from_slice(key.as_bytes());
    buf.extend_from_slice(&4_u32.to_le_bytes());
    buf.extend_from_slice(&val.to_le_bytes());
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}
