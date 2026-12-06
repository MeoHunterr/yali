use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::brand::ModelBrand;
use crate::error::CoreError;
use crate::hardware::{HardwareProfile, OffloadPlan};

const OS_VRAM_HEADROOM_BYTES: u64 = 512 * 1024 * 1024;
const OS_RAM_HEADROOM_BYTES: u64 = 1024 * 1024 * 1024;
const RUNTIME_OVERHEAD_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelCapability {
    Vision,
    ToolUse,
    Reasoning,
    Coding,
}

impl fmt::Display for ModelCapability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Vision => f.write_str("vision"),
            Self::ToolUse => f.write_str("tool_use"),
            Self::Reasoning => f.write_str("reasoning"),
            Self::Coding => f.write_str("coding"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HubSortOrder {
    #[default]
    Trending,
    MostDownloads,
    MostLikes,
    RecentlyUpdated,
}

impl fmt::Display for HubSortOrder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Trending => f.write_str("trending"),
            Self::MostDownloads => f.write_str("most_downloads"),
            Self::MostLikes => f.write_str("most_likes"),
            Self::RecentlyUpdated => f.write_str("recently_updated"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubSearchQuery {
    pub query: String,
    pub sort: HubSortOrder,
    pub fits_device_only: bool,
    pub capability: Option<ModelCapability>,
    pub limit: u32,
}

impl Default for HubSearchQuery {
    fn default() -> Self {
        Self {
            query: String::new(),
            sort: HubSortOrder::Trending,
            fits_device_only: false,
            capability: None,
            limit: 24,
        }
    }
}

impl HubSearchQuery {
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.limit == 0 || self.limit > 100 {
            return Err(CoreError::Validation(
                "hub search limit must be within 1..=100".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FitVerdict {
    FitsInVram,
    PartialGpuOffload,
    FitsInSystemRam,
    LikelyTooLarge,
}

impl fmt::Display for FitVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FitsInVram => f.write_str("fits_in_vram"),
            Self::PartialGpuOffload => f.write_str("partial_gpu_offload"),
            Self::FitsInSystemRam => f.write_str("fits_in_system_ram"),
            Self::LikelyTooLarge => f.write_str("likely_too_large"),
        }
    }
}

impl FitVerdict {
    pub const fn fits_on_device(self) -> bool {
        !matches!(self, Self::LikelyTooLarge)
    }

    /// Evaluates quantization memory fit against host VRAM and system RAM budgets.
    pub fn evaluate(
        profile: &HardwareProfile,
        total_bytes: u64,
        offload_plan: Option<&OffloadPlan>,
    ) -> Self {
        let usable_vram = profile
            .primary_free_vram_bytes()
            .saturating_sub(OS_VRAM_HEADROOM_BYTES);
        let ram_headroom = if profile.total_system_ram_bytes <= 8 * 1024 * 1024 * 1024 {
            OS_RAM_HEADROOM_BYTES / 2
        } else {
            OS_RAM_HEADROOM_BYTES
        };
        let usable_ram = profile
            .available_system_ram_bytes
            .saturating_sub(ram_headroom);
        let runtime_total = total_bytes.saturating_add(RUNTIME_OVERHEAD_BYTES);

        if let Some(plan) = offload_plan {
            if plan.fits_entirely_in_vram && plan.estimated_vram_bytes <= usable_vram {
                return Self::FitsInVram;
            }
            if plan.n_gpu_layers > 0 {
                let offloaded = plan.estimated_vram_bytes.min(total_bytes);
                if runtime_total.saturating_sub(offloaded) <= usable_ram {
                    return Self::PartialGpuOffload;
                }
            }
        } else if !profile.gpus.is_empty() && runtime_total <= usable_vram {
            return Self::FitsInVram;
        } else if !profile.gpus.is_empty()
            && usable_vram >= 1024 * 1024 * 1024
            && runtime_total.saturating_sub(usable_vram / 2) <= usable_ram
        {
            return Self::PartialGpuOffload;
        }

        if runtime_total <= usable_ram {
            Self::FitsInSystemRam
        } else {
            Self::LikelyTooLarge
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubModelSummary {
    pub repo_id: String,
    pub author: String,
    pub display_name: String,
    pub downloads: u64,
    pub likes: u64,
    pub updated_at: Option<String>,
    pub parameter_label: Option<String>,
    pub architecture: Option<String>,
    pub capabilities: Vec<ModelCapability>,
    #[serde(default)]
    pub is_verified: bool,
    #[serde(default)]
    pub brand_kind: ModelBrand,
}

impl HubModelSummary {
    pub fn validate(&self) -> Result<(), CoreError> {
        validate_repo_id(&self.repo_id)?;
        if self.author.trim().is_empty() {
            return Err(CoreError::Validation(
                "hub model author must not be empty".to_owned(),
            ));
        }
        if self.display_name.trim().is_empty() {
            return Err(CoreError::Validation(
                "hub model display_name must not be empty".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantFile {
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: Option<String>,
}

impl QuantFile {
    pub fn validate(&self) -> Result<(), CoreError> {
        validate_relative_filename(&self.filename)?;
        if self.size_bytes == 0 {
            return Err(CoreError::Validation(format!(
                "quant file {} size_bytes must be greater than zero",
                self.filename
            )));
        }
        if let Some(hash) = &self.sha256
            && !is_valid_sha256_hex(hash)
        {
            return Err(CoreError::Validation(format!(
                "invalid sha256 hex digest for {}",
                self.filename
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantOption {
    pub quant_label: String,
    pub primary_and_shard_files: Vec<QuantFile>,
    pub mmproj_file: Option<QuantFile>,
    pub total_bytes: u64,
    pub sha256_hashes: BTreeMap<String, String>,
    pub fit_verdict: FitVerdict,
    pub estimated_vram_bytes: u64,
}

impl QuantOption {
    pub fn primary_file(&self) -> Option<&QuantFile> {
        self.primary_and_shard_files.first()
    }

    pub fn all_files(&self) -> Vec<QuantFile> {
        let mut out = self.primary_and_shard_files.clone();
        if let Some(mmproj) = &self.mmproj_file {
            out.push(mmproj.clone());
        }
        out
    }

    pub fn validate(&self) -> Result<(), CoreError> {
        if self.quant_label.trim().is_empty() {
            return Err(CoreError::Validation(
                "quant_label must not be empty".to_owned(),
            ));
        }
        if self.primary_and_shard_files.is_empty() {
            return Err(CoreError::Validation(
                "primary_and_shard_files must not be empty".to_owned(),
            ));
        }
        let mut expected_total = 0_u64;
        for file in &self.primary_and_shard_files {
            file.validate()?;
            expected_total = expected_total.saturating_add(file.size_bytes);
        }
        if let Some(mmproj) = &self.mmproj_file {
            mmproj.validate()?;
            expected_total = expected_total.saturating_add(mmproj.size_bytes);
        }
        if self.total_bytes != expected_total {
            return Err(CoreError::Validation(
                "quant total_bytes does not match sum of file sizes".to_owned(),
            ));
        }
        for hash in self.sha256_hashes.values() {
            if !is_valid_sha256_hex(hash) {
                return Err(CoreError::Validation(
                    "invalid sha256 in sha256_hashes".to_owned(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubModelDetails {
    pub summary: HubModelSummary,
    pub context_length: Option<u32>,
    pub quant_options: Vec<QuantOption>,
    pub readme_markdown: String,
}

impl HubModelDetails {
    pub fn validate(&self) -> Result<(), CoreError> {
        self.summary.validate()?;
        if self.context_length == Some(0) {
            return Err(CoreError::Validation(
                "hub context_length must be greater than zero when set".to_owned(),
            ));
        }
        for option in &self.quant_options {
            option.validate()?;
        }
        Ok(())
    }
}

pub fn validate_repo_id(repo_id: &str) -> Result<(), CoreError> {
    if has_ascii_control(repo_id) || repo_id != repo_id.trim() {
        return Err(CoreError::Validation(format!(
            "invalid repo_id whitespace or control chars: {repo_id}"
        )));
    }
    let Some((author, name)) = repo_id.split_once('/') else {
        return Err(CoreError::Validation(
            "repo_id must have 'author/repo' format".to_owned(),
        ));
    };
    if author.is_empty()
        || name.is_empty()
        || name.contains('/')
        || repo_id.contains('\\')
        || repo_id.contains(':')
        || is_unsafe_path_segment(author)
        || is_unsafe_path_segment(name)
    {
        return Err(CoreError::Validation(format!("invalid repo_id: {repo_id}")));
    }
    Ok(())
}

pub fn validate_relative_filename(filename: &str) -> Result<(), CoreError> {
    if filename.is_empty()
        || has_ascii_control(filename)
        || filename.starts_with('/')
        || filename.contains('\\')
        || filename.contains(':')
    {
        return Err(CoreError::Validation(format!(
            "unsafe relative filename: {filename}"
        )));
    }
    for segment in filename.split('/') {
        if is_unsafe_path_segment(segment) {
            return Err(CoreError::Validation(format!(
                "unsafe path segment in filename: {filename}"
            )));
        }
    }
    Ok(())
}

fn has_ascii_control(value: &str) -> bool {
    value.bytes().any(|b| b < 0x20 || b == 0x7F)
}

fn is_unsafe_path_segment(segment: &str) -> bool {
    const WINDOWS_RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if segment.is_empty()
        || segment == "."
        || segment == ".."
        || segment.ends_with('.')
        || segment.ends_with(' ')
    {
        return true;
    }
    let stem = segment
        .split('.')
        .next()
        .unwrap_or(segment)
        .trim_end_matches(' ');
    WINDOWS_RESERVED
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
}

pub fn is_valid_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}
