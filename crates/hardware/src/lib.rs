#![forbid(unsafe_code)]

pub mod gguf;
mod gguf_kv;
mod gguf_reader;
mod gguf_types;
pub mod inspector;
pub mod planner;
pub mod probe;
mod probe_gpu;

pub type HardwareResult<T> = Result<T, yali_core::CoreError>;

pub use gguf::{
    MmprojMetadata, aggregate_companion_shard_bytes, inspect_mmproj_file, inspect_mmproj_header,
    parse_gguf_file, parse_gguf_header,
};
pub use inspector::{QuantFitInput, inspect_quant_fit, verify_gguf_magic, verify_gguf_magic_file};
pub use planner::{
    ManualOffloadOptions, estimate_kv_cache_total_bytes, estimate_manual_offload,
    estimate_manual_offload_with_mmproj, estimate_manual_offload_with_options,
    mmproj_vram_overhead, plan_offload, plan_offload_with_mmproj, plan_offload_with_options,
};
pub use probe::SystemHardwareProbe;
