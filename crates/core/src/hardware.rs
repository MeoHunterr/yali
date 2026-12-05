use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Apple,
    Intel,
    Unknown,
}

impl fmt::Display for GpuVendor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nvidia => f.write_str("nvidia"),
            Self::Amd => f.write_str("amd"),
            Self::Apple => f.write_str("apple"),
            Self::Intel => f.write_str("intel"),
            Self::Unknown => f.write_str("unknown"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuDevice {
    pub index: u32,
    pub name: String,
    pub vendor: GpuVendor,
    pub total_vram_bytes: u64,
    pub free_vram_bytes: u64,
}

impl GpuDevice {
    /// Validates GPU name and VRAM capacity bounds.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.name.trim().is_empty() {
            return Err(CoreError::Validation(
                "gpu name must not be empty".to_owned(),
            ));
        }
        if self.free_vram_bytes > self.total_vram_bytes {
            return Err(CoreError::Validation(
                "gpu free_vram_bytes must not exceed total_vram_bytes".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareProfile {
    pub total_system_ram_bytes: u64,
    pub available_system_ram_bytes: u64,
    pub cpu_cores: u32,
    pub gpus: Vec<GpuDevice>,
}

impl HardwareProfile {
    pub fn total_vram_bytes(&self) -> u64 {
        self.gpus
            .iter()
            .fold(0_u64, |acc, gpu| acc.saturating_add(gpu.total_vram_bytes))
    }

    pub fn free_vram_bytes(&self) -> u64 {
        self.gpus
            .iter()
            .fold(0_u64, |acc, gpu| acc.saturating_add(gpu.free_vram_bytes))
    }

    /// Validates system memory, CPU core count, and every reported GPU device.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.available_system_ram_bytes > self.total_system_ram_bytes {
            return Err(CoreError::Validation(
                "available_system_ram_bytes must not exceed total_system_ram_bytes".to_owned(),
            ));
        }
        if self.cpu_cores == 0 {
            return Err(CoreError::Validation(
                "cpu_cores must be greater than zero".to_owned(),
            ));
        }
        for gpu in &self.gpus {
            gpu.validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OffloadPlan {
    pub n_gpu_layers: u32,
    pub total_layers: u32,
    pub estimated_vram_bytes: u64,
    pub fits_entirely_in_vram: bool,
}

impl OffloadPlan {
    /// Validates layer counts and full-VRAM fit consistency.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.n_gpu_layers > self.total_layers {
            return Err(CoreError::Validation(
                "n_gpu_layers must not exceed total_layers".to_owned(),
            ));
        }
        if self.fits_entirely_in_vram && self.n_gpu_layers < self.total_layers {
            return Err(CoreError::Validation(
                "fits_entirely_in_vram requires n_gpu_layers == total_layers".to_owned(),
            ));
        }
        Ok(())
    }
}
