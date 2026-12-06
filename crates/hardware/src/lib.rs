#![forbid(unsafe_code)]

pub mod gguf;
pub mod inspector;
pub mod planner;
pub mod probe;
mod probe_gpu;

pub type HardwareResult<T> = Result<T, yali_core::CoreError>;

pub use gguf::{parse_gguf_file, parse_gguf_header};
pub use inspector::{QuantFitInput, inspect_quant_fit, verify_gguf_magic, verify_gguf_magic_file};
pub use planner::{estimate_manual_offload, plan_offload};
pub use probe::SystemHardwareProbe;
