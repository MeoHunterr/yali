use std::error::Error;
use std::fs;
use std::io::Cursor;
use std::time::{SystemTime, UNIX_EPOCH};

use yali_core::CoreError;
use yali_hardware::{parse_gguf_file, parse_gguf_header};

struct GgufTestBuilder {
    bytes: Vec<u8>,
}

impl GgufTestBuilder {
    fn new(version: u32, tensor_count: u64, kv_count: u64) -> Self {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GGUF");
        bytes.extend_from_slice(&version.to_le_bytes());
        bytes.extend_from_slice(&tensor_count.to_le_bytes());
        bytes.extend_from_slice(&kv_count.to_le_bytes());
        Self { bytes }
    }

    fn write_str_raw(&mut self, s: &str) {
        self.bytes
            .extend_from_slice(&(s.len() as u64).to_le_bytes());
        self.bytes.extend_from_slice(s.as_bytes());
    }

    fn kv_string(&mut self, key: &str, val: &str) -> &mut Self {
        self.write_str_raw(key);
        self.bytes.extend_from_slice(&8_u32.to_le_bytes());
        self.write_str_raw(val);
        self
    }

    fn kv_u32(&mut self, key: &str, val: u32) -> &mut Self {
        self.write_str_raw(key);
        self.bytes.extend_from_slice(&4_u32.to_le_bytes());
        self.bytes.extend_from_slice(&val.to_le_bytes());
        self
    }

    fn kv_i32(&mut self, key: &str, val: i32) -> &mut Self {
        self.write_str_raw(key);
        self.bytes.extend_from_slice(&5_u32.to_le_bytes());
        self.bytes.extend_from_slice(&val.to_le_bytes());
        self
    }

    fn kv_u64(&mut self, key: &str, val: u64) -> &mut Self {
        self.write_str_raw(key);
        self.bytes.extend_from_slice(&10_u32.to_le_bytes());
        self.bytes.extend_from_slice(&val.to_le_bytes());
        self
    }

    fn kv_bool(&mut self, key: &str, val: bool) -> &mut Self {
        self.write_str_raw(key);
        self.bytes.extend_from_slice(&7_u32.to_le_bytes());
        self.bytes.push(u8::from(val));
        self
    }

    fn kv_f32(&mut self, key: &str, val: f32) -> &mut Self {
        self.write_str_raw(key);
        self.bytes.extend_from_slice(&6_u32.to_le_bytes());
        self.bytes.extend_from_slice(&val.to_le_bytes());
        self
    }

    fn kv_string_array(&mut self, key: &str, items: &[&str]) -> &mut Self {
        self.write_str_raw(key);
        self.bytes.extend_from_slice(&9_u32.to_le_bytes());
        self.bytes.extend_from_slice(&8_u32.to_le_bytes());
        self.bytes
            .extend_from_slice(&(items.len() as u64).to_le_bytes());
        for item in items {
            self.write_str_raw(item);
        }
        self
    }

    fn kv_f32_array(&mut self, key: &str, items: &[f32]) -> &mut Self {
        self.write_str_raw(key);
        self.bytes.extend_from_slice(&9_u32.to_le_bytes());
        self.bytes.extend_from_slice(&6_u32.to_le_bytes());
        self.bytes
            .extend_from_slice(&(items.len() as u64).to_le_bytes());
        for item in items {
            self.bytes.extend_from_slice(&item.to_le_bytes());
        }
        self
    }

    fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

#[test]
fn parses_valid_gguf_v3_header_without_tensor_weights() -> Result<(), Box<dyn Error>> {
    let mut builder = GgufTestBuilder::new(3, 291, 9);
    builder
        .kv_string("general.name", "Llama 3 8B Instruct")
        .kv_bool("general.finetuned", true)
        .kv_f32("llama.rope.freq_base", 500_000.0)
        .kv_string_array("tokenizer.ggml.tokens", &["<bos>", "hello", "world"])
        .kv_f32_array("tokenizer.ggml.scores", &[0.0, -1.5, -2.25])
        .kv_u32("llama.block_count", 32)
        .kv_u32("llama.context_length", 8192)
        .kv_string("general.architecture", "llama")
        .kv_u32("general.file_type", 15);

    let file_size = 4_683_073_536_u64;
    let cursor = Cursor::new(builder.finish());
    let metadata = parse_gguf_header(cursor, file_size)?;
    metadata.validate()?;

    assert_eq!(metadata.architecture, "llama");
    assert_eq!(metadata.quantization, "Q4_K_M");
    assert_eq!(metadata.block_count, 32);
    assert_eq!(metadata.context_length, 8192);
    assert_eq!(metadata.file_size_bytes, file_size);
    assert!(metadata.parameter_count > 7_000_000_000);
    Ok(())
}

#[test]
fn parses_gguf_v2_and_file_helper() -> Result<(), Box<dyn Error>> {
    let mut builder = GgufTestBuilder::new(2, 196, 5);
    builder
        .kv_string("general.architecture", "qwen2")
        .kv_i32("qwen2.block_count", 28)
        .kv_i32("qwen2.context_length", 32_768)
        .kv_u32("general.file_type", 7)
        .kv_u64("general.parameter_count", 7_615_616_512);
    let header_bytes = builder.finish();

    let from_cursor = parse_gguf_header(Cursor::new(header_bytes.clone()), 8_100_000_000)?;
    assert_eq!(from_cursor.architecture, "qwen2");
    assert_eq!(from_cursor.quantization, "Q8_0");
    assert_eq!(from_cursor.block_count, 28);
    assert_eq!(from_cursor.context_length, 32_768);
    assert_eq!(from_cursor.parameter_count, 7_615_616_512);

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let temp_path =
        std::env::temp_dir().join(format!("yali_gguf_v2_{}_{stamp}.gguf", std::process::id()));
    fs::write(&temp_path, &header_bytes)?;
    let from_file = parse_gguf_file(&temp_path);
    let _ = fs::remove_file(&temp_path);
    let from_file = from_file?;
    assert_eq!(from_file.file_size_bytes, header_bytes.len() as u64);
    assert_eq!(from_file.block_count, 28);
    Ok(())
}

#[test]
fn rejects_invalid_magic_and_unsupported_versions() {
    let mut bad_magic = GgufTestBuilder::new(3, 1, 0).finish();
    bad_magic[..4].copy_from_slice(b"NOPE");
    assert!(matches!(
        parse_gguf_header(Cursor::new(bad_magic), 1024),
        Err(CoreError::Validation(_))
    ));

    let v1 = GgufTestBuilder::new(1, 1, 0).finish();
    assert!(matches!(
        parse_gguf_header(Cursor::new(v1), 1024),
        Err(CoreError::Validation(_))
    ));

    let v4 = GgufTestBuilder::new(4, 1, 0).finish();
    assert!(matches!(
        parse_gguf_header(Cursor::new(v4), 1024),
        Err(CoreError::Validation(_))
    ));
}

#[test]
fn rejects_truncated_streams() {
    let mut builder = GgufTestBuilder::new(3, 10, 4);
    builder
        .kv_string("general.architecture", "llama")
        .kv_u32("llama.block_count", 32)
        .kv_u32("llama.context_length", 4096)
        .kv_u32("general.file_type", 15);
    let valid = builder.finish();

    for cut in [0, 2, 12, 24, 35, valid.len() - 1] {
        let truncated = valid[..cut].to_vec();
        assert!(
            matches!(
                parse_gguf_header(Cursor::new(truncated), 1_000_000),
                Err(CoreError::Validation(_))
            ),
            "expected error at truncation offset {cut}"
        );
    }
}

#[test]
fn rejects_oversized_length_prefixes_without_oom() {
    let huge_kv_count = GgufTestBuilder::new(3, 10, u64::MAX).finish();
    assert!(matches!(
        parse_gguf_header(Cursor::new(huge_kv_count), 1_000_000),
        Err(CoreError::Validation(_))
    ));

    let huge_tensor_count = GgufTestBuilder::new(3, u64::MAX, 0).finish();
    assert!(matches!(
        parse_gguf_header(Cursor::new(huge_tensor_count), 1_000_000),
        Err(CoreError::Validation(_))
    ));

    let mut huge_key = GgufTestBuilder::new(3, 1, 1).finish();
    huge_key.extend_from_slice(&u64::MAX.to_le_bytes());
    assert!(matches!(
        parse_gguf_header(Cursor::new(huge_key), 1_000_000),
        Err(CoreError::Validation(_))
    ));

    let mut huge_arch_str = GgufTestBuilder::new(3, 1, 1);
    huge_arch_str.write_str_raw("general.architecture");
    huge_arch_str.bytes.extend_from_slice(&8_u32.to_le_bytes());
    huge_arch_str
        .bytes
        .extend_from_slice(&(64_u64 * 1024 * 1024).to_le_bytes());
    assert!(matches!(
        parse_gguf_header(Cursor::new(huge_arch_str.finish()), 1_000_000),
        Err(CoreError::Validation(_))
    ));

    let mut huge_array = GgufTestBuilder::new(3, 1, 1);
    huge_array.write_str_raw("tokenizer.ggml.tokens");
    huge_array.bytes.extend_from_slice(&9_u32.to_le_bytes());
    huge_array.bytes.extend_from_slice(&8_u32.to_le_bytes());
    huge_array.bytes.extend_from_slice(&u64::MAX.to_le_bytes());
    assert!(matches!(
        parse_gguf_header(Cursor::new(huge_array.finish()), 1_000_000),
        Err(CoreError::Validation(_))
    ));
}

#[test]
fn rejects_missing_required_fields_and_zero_file_size() {
    let mut missing_block_count = GgufTestBuilder::new(3, 1, 3);
    missing_block_count
        .kv_string("general.architecture", "llama")
        .kv_u32("llama.context_length", 4096)
        .kv_u32("general.file_type", 15);
    let bytes = missing_block_count.finish();

    assert!(matches!(
        parse_gguf_header(Cursor::new(bytes), 1_000_000),
        Err(CoreError::Validation(_))
    ));

    let mut complete = GgufTestBuilder::new(3, 1, 4);
    complete
        .kv_string("general.architecture", "llama")
        .kv_u32("llama.block_count", 32)
        .kv_u32("llama.context_length", 4096)
        .kv_u32("general.file_type", 15);
    assert!(matches!(
        parse_gguf_header(Cursor::new(complete.finish()), 0),
        Err(CoreError::Validation(_))
    ));
}
