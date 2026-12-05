use std::fmt;

use serde::{Deserialize, Serialize};

use crate::hardware::{GpuVendor, HardwareProfile};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetOs {
    Linux,
    Windows,
    MacOs,
}

impl TargetOs {
    pub const fn current() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }
}

impl fmt::Display for TargetOs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Linux => f.write_str("linux"),
            Self::Windows => f.write_str("windows"),
            Self::MacOs => f.write_str("macos"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineBackend {
    Vulkan,
    Cuda,
    Cpu,
}

impl EngineBackend {
    pub fn recommended_for(hardware: Option<&HardwareProfile>) -> Self {
        let has_vulkan_capable_gpu = hardware.is_some_and(|hw| {
            hw.gpus.iter().any(|g| {
                matches!(
                    g.vendor,
                    GpuVendor::Nvidia | GpuVendor::Amd | GpuVendor::Intel
                )
            })
        });
        if has_vulkan_capable_gpu {
            Self::Vulkan
        } else {
            Self::Cpu
        }
    }

    /// Computes ordered backend fallback candidates from host GPU vendors and optional user preference.
    pub fn candidate_order(
        hardware: Option<&HardwareProfile>,
        preferred: Option<Self>,
    ) -> Vec<Self> {
        let has_nvidia =
            hardware.is_some_and(|hw| hw.gpus.iter().any(|g| g.vendor == GpuVendor::Nvidia));
        let has_amd_or_intel = hardware.is_some_and(|hw| {
            hw.gpus
                .iter()
                .any(|g| matches!(g.vendor, GpuVendor::Amd | GpuVendor::Intel))
        });

        match preferred {
            Some(Self::Cpu) => vec![Self::Cpu],
            Some(Self::Cuda) => vec![Self::Cuda, Self::Vulkan, Self::Cpu],
            Some(Self::Vulkan) => {
                if has_nvidia {
                    vec![Self::Vulkan, Self::Cuda, Self::Cpu]
                } else {
                    vec![Self::Vulkan, Self::Cpu]
                }
            }
            None => {
                if has_nvidia {
                    vec![Self::Vulkan, Self::Cuda, Self::Cpu]
                } else if has_amd_or_intel {
                    vec![Self::Vulkan, Self::Cpu]
                } else {
                    vec![Self::Cpu]
                }
            }
        }
    }
}

impl fmt::Display for EngineBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Vulkan => f.write_str("vulkan"),
            Self::Cuda => f.write_str("cuda"),
            Self::Cpu => f.write_str("cpu"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineInstallPhase {
    ResolvingRelease,
    Downloading,
    Extracting,
    Verifying,
    Completed,
    Failed,
}

impl EngineInstallPhase {
    pub const fn is_active(self) -> bool {
        matches!(
            self,
            Self::ResolvingRelease | Self::Downloading | Self::Extracting | Self::Verifying
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineInstallProgress {
    pub phase: EngineInstallPhase,
    pub release_tag: Option<String>,
    pub asset_name: Option<String>,
    pub backend: EngineBackend,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub speed_bps: u64,
    pub installed_binary_path: Option<String>,
    pub version_output: Option<String>,
    pub error: Option<String>,
}
