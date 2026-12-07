#![allow(clippy::too_many_lines)]

use std::error::Error;
use std::fs;
use std::io::Cursor;
use std::time::{SystemTime, UNIX_EPOCH};

use yali_core::{CoreError, GgufMetadata, GpuDevice, GpuVendor, HardwareProfile};
use yali_hardware::{
    inspect_mmproj_header, mmproj_vram_overhead, parse_gguf_file, parse_gguf_header, plan_offload,
    plan_offload_with_mmproj,
};

const GIB: u64 = 1024 * 1024 * 1024;
const MIB: u64 = 1024 * 1024;

struct GgufBuilder {
    bytes: Vec<u8>,
}

impl GgufBuilder {
    fn new(version: u32, tensor_count: u64, kv_count: u64) -> Self {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GGUF");
        bytes.extend_from_slice(&version.to_le_bytes());
        bytes.extend_from_slice(&tensor_count.to_le_bytes());
        bytes.extend_from_slice(&kv_count.to_le_bytes());
        Self { bytes }
    }

    fn write_str(&mut self, s: &str) {
        self.bytes
            .extend_from_slice(&(s.len() as u64).to_le_bytes());
        self.bytes.extend_from_slice(s.as_bytes());
    }

    fn kv_string(&mut self, key: &str, val: &str) -> &mut Self {
        self.write_str(key);
        self.bytes.extend_from_slice(&8_u32.to_le_bytes());
        self.write_str(val);
        self
    }

    fn kv_u32(&mut self, key: &str, val: u32) -> &mut Self {
        self.write_str(key);
        self.bytes.extend_from_slice(&4_u32.to_le_bytes());
        self.bytes.extend_from_slice(&val.to_le_bytes());
        self
    }

    fn kv_bool(&mut self, key: &str, val: bool) -> &mut Self {
        self.write_str(key);
        self.bytes.extend_from_slice(&7_u32.to_le_bytes());
        self.bytes.push(u8::from(val));
        self
    }

    fn tensor_info(&mut self, name: &str, dims: &[u64], ggml_type: u32, offset: u64) -> &mut Self {
        self.write_str(name);
        self.bytes
            .extend_from_slice(&(dims.len() as u32).to_le_bytes());
        for &d in dims {
            self.bytes.extend_from_slice(&d.to_le_bytes());
        }
        self.bytes.extend_from_slice(&ggml_type.to_le_bytes());
        self.bytes.extend_from_slice(&offset.to_le_bytes());
        self
    }

    fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

#[test]
fn rejects_standalone_mmproj_as_primary_model_with_actionable_message() -> Result<(), Box<dyn Error>>
{
    let mut audio_mmproj = GgufBuilder::new(3, 0, 5);
    audio_mmproj
        .kv_string("general.architecture", "clip")
        .kv_string("general.type", "mmproj")
        .kv_u32("general.file_type", 32)
        .kv_bool("clip.has_audio_encoder", true)
        .kv_string("clip.audio.projector_type", "qwen3a");
    let raw_audio = audio_mmproj.finish();

    let err = parse_gguf_header(Cursor::new(raw_audio.clone()), 640 * MIB);
    let Err(CoreError::Validation(msg)) = err else {
        return Err(format!("expected validation error, got {err:?}").into());
    };
    assert!(msg.contains("Audio/ASR"), "got: {msg}");
    assert!(msg.contains("companion projector"), "got: {msg}");

    let inspected_audio = inspect_mmproj_header(Cursor::new(raw_audio), 640 * MIB)?;
    assert!(!inspected_audio.has_vision_encoder);
    assert!(inspected_audio.has_audio_encoder);
    assert!(inspected_audio.is_audio_only());
    assert_eq!(inspected_audio.projector_type.as_deref(), Some("qwen3a"));

    let mut vision_mmproj = GgufBuilder::new(3, 0, 5);
    vision_mmproj
        .kv_string("general.architecture", "clip")
        .kv_string("general.type", "mmproj")
        .kv_u32("general.file_type", 1)
        .kv_bool("clip.has_vision_encoder", true)
        .kv_string("clip.projector_type", "qwen3vl_merger");
    let raw_vision = vision_mmproj.finish();
    let inspected_vision = inspect_mmproj_header(Cursor::new(raw_vision), 500 * MIB)?;
    assert!(inspected_vision.has_vision_encoder);
    assert!(!inspected_vision.is_audio_only());
    assert_eq!(
        inspected_vision.projector_type.as_deref(),
        Some("qwen3vl_merger")
    );
    Ok(())
}

#[test]
fn rejects_truncated_gguf_tensor_payload_and_aggregates_shards() -> Result<(), Box<dyn Error>> {
    let mut b = GgufBuilder::new(3, 1, 4);
    b.kv_string("general.architecture", "llama")
        .kv_u32("llama.block_count", 26)
        .kv_u32("llama.context_length", 4096)
        .kv_u32("general.file_type", 7)
        .tensor_info("output_norm.weight", &[1024], 0, 0);
    let header = b.finish();
    let aligned_start = header.len().div_ceil(32) * 32;
    let required_total = (aligned_start + 1024 * 4) as u64;

    assert!(matches!(
        parse_gguf_header(Cursor::new(header.clone()), required_total - 1),
        Err(CoreError::Validation(msg)) if msg.contains("truncated or corrupt")
    ));
    let parsed = parse_gguf_header(Cursor::new(header.clone()), required_total)?;
    assert_eq!(parsed.block_count, 26);

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let dir = std::env::temp_dir().join(format!("yali_shards_{}_{stamp}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let shard1 = dir.join("model-00001-of-00002.gguf");
    let shard2 = dir.join("model-00002-of-00002.gguf");
    let mut shard1_bytes = header;
    shard1_bytes.resize(required_total as usize, 0);
    fs::write(&shard1, &shard1_bytes)?;
    fs::write(&shard2, vec![0_u8; 8192])?;

    let meta = parse_gguf_file(&shard1)?;
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(meta.file_size_bytes, required_total + 8192);
    Ok(())
}

#[test]
fn kv_head_metadata_mmproj_vram_and_primary_gpu_budget_calibrate_planner()
-> Result<(), Box<dyn Error>> {
    let mut gemma = GgufBuilder::new(3, 0, 9);
    gemma
        .kv_string("general.architecture", "gemma3")
        .kv_u32("gemma3.block_count", 26)
        .kv_u32("gemma3.context_length", 32_768)
        .kv_u32("gemma3.embedding_length", 1152)
        .kv_u32("gemma3.attention.head_count", 4)
        .kv_u32("gemma3.attention.head_count_kv", 1)
        .kv_u32("gemma3.attention.key_length", 256)
        .kv_u32("gemma3.attention.value_length", 256)
        .kv_u32("general.file_type", 7);
    let meta = parse_gguf_header(Cursor::new(gemma.finish()), 1_069_306_368)?;
    assert_eq!(meta.kv_head_count, Some(1));
    assert_eq!(meta.kv_key_length, Some(256));
    assert_eq!(meta.kv_value_length, Some(256));

    let hybrid_hw = HardwareProfile {
        total_system_ram_bytes: 32 * GIB,
        available_system_ram_bytes: 24 * GIB,
        cpu_cores: 16,
        gpus: vec![
            GpuDevice {
                index: 0,
                name: "NVIDIA RTX 3070".to_owned(),
                vendor: GpuVendor::Nvidia,
                total_vram_bytes: 8 * GIB,
                free_vram_bytes: 6 * GIB,
            },
            GpuDevice {
                index: 1,
                name: "Intel UHD iGPU".to_owned(),
                vendor: GpuVendor::Intel,
                total_vram_bytes: 2 * GIB,
                free_vram_bytes: 2 * GIB,
            },
        ],
    };
    assert_eq!(hybrid_hw.primary_free_vram_bytes(), 6 * GIB);

    let plan = plan_offload(&hybrid_hw, &meta, 4096)?;
    assert_eq!(plan.n_gpu_layers, 27);
    assert_eq!(plan.total_layers, 27);
    assert!(plan.fits_entirely_in_vram);
    let predicted_mib = plan.estimated_vram_bytes / MIB;
    assert!(
        (1000..=1300).contains(&predicted_mib),
        "expected calibrated gemma-3-1b VRAM near ~1,124 MiB, got {predicted_mib} MiB"
    );

    let mmproj_bytes = 500 * MIB;
    let vl_plan = plan_offload_with_mmproj(&hybrid_hw, &meta, 4096, mmproj_bytes)?;
    assert_eq!(
        vl_plan.estimated_vram_bytes,
        plan.estimated_vram_bytes + mmproj_vram_overhead(mmproj_bytes)
    );

    let big_model = GgufMetadata {
        architecture: "llama".to_owned(),
        parameter_count: 11_000_000_000,
        quantization: "Q4_K_M".to_owned(),
        block_count: 40,
        context_length: 8192,
        file_size_bytes: 6 * GIB,
        kv_head_count: Some(8),
        kv_key_length: Some(128),
        kv_value_length: Some(128),
    };
    let hybrid_big = plan_offload(&hybrid_hw, &big_model, 4096)?;
    assert!(!hybrid_big.fits_entirely_in_vram);
    assert!(hybrid_big.estimated_vram_bytes <= 6 * GIB - 512 * MIB);
    Ok(())
}
