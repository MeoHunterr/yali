use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::hub::{QuantFile, QuantOption, validate_repo_id};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DownloadId(String);

impl DownloadId {
    pub fn new(id: impl Into<String>) -> Result<Self, CoreError> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(CoreError::Validation(
                "download id must not be empty".to_owned(),
            ));
        }
        Ok(Self(id))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DownloadId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for DownloadId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadState {
    Queued,
    Downloading,
    Paused,
    Verifying,
    Completed,
    Failed,
    Cancelled,
}

impl DownloadState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Downloading => "downloading",
            Self::Paused => "paused",
            Self::Verifying => "verifying",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn from_db_str(raw: &str) -> Result<Self, CoreError> {
        match raw {
            "queued" => Ok(Self::Queued),
            "downloading" => Ok(Self::Downloading),
            "paused" => Ok(Self::Paused),
            "verifying" => Ok(Self::Verifying),
            "completed" => Ok(Self::Completed),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(CoreError::Validation(format!(
                "unknown download state: {other}"
            ))),
        }
    }

    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }

    pub const fn is_resumable(self) -> bool {
        matches!(self, Self::Queued | Self::Paused | Self::Failed)
    }
}

impl fmt::Display for DownloadState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadJob {
    pub id: DownloadId,
    pub repo_id: String,
    pub quant_label: String,
    pub target_dir: PathBuf,
    pub files: Vec<QuantFile>,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bps: u64,
    pub eta_secs: Option<u64>,
    pub state: DownloadState,
    pub error: Option<String>,
    pub supports_reasoning: bool,
    pub created_at_unix_ms: i64,
    pub updated_at_unix_ms: i64,
}

impl DownloadJob {
    pub fn from_quant_option(
        id: DownloadId,
        repo_id: impl Into<String>,
        option: &QuantOption,
        target_dir: PathBuf,
        supports_reasoning: bool,
        now_unix_ms: i64,
    ) -> Result<Self, CoreError> {
        let job = Self {
            id,
            repo_id: repo_id.into(),
            quant_label: option.quant_label.clone(),
            target_dir,
            files: option.all_files(),
            downloaded_bytes: 0,
            total_bytes: option.total_bytes,
            speed_bps: 0,
            eta_secs: None,
            state: DownloadState::Queued,
            error: None,
            supports_reasoning,
            created_at_unix_ms: now_unix_ms,
            updated_at_unix_ms: now_unix_ms,
        };
        job.validate()?;
        Ok(job)
    }

    pub fn validate(&self) -> Result<(), CoreError> {
        if self.id.as_str().trim().is_empty() {
            return Err(CoreError::Validation(
                "download id must not be empty".to_owned(),
            ));
        }
        validate_repo_id(&self.repo_id)?;
        if self.quant_label.trim().is_empty() {
            return Err(CoreError::Validation(
                "download quant_label must not be empty".to_owned(),
            ));
        }
        if self.target_dir.as_os_str().is_empty() {
            return Err(CoreError::Validation(
                "download target_dir must not be empty".to_owned(),
            ));
        }
        if self.files.is_empty() {
            return Err(CoreError::Validation(
                "download files must not be empty".to_owned(),
            ));
        }
        let mut sum = 0_u64;
        for file in &self.files {
            file.validate()?;
            sum = sum.saturating_add(file.size_bytes);
        }
        if self.total_bytes == 0 || self.total_bytes != sum {
            return Err(CoreError::Validation(
                "download total_bytes must equal positive sum of file sizes".to_owned(),
            ));
        }
        if self.downloaded_bytes > self.total_bytes {
            return Err(CoreError::Validation(
                "downloaded_bytes must not exceed total_bytes".to_owned(),
            ));
        }
        if self.updated_at_unix_ms < self.created_at_unix_ms {
            return Err(CoreError::Validation(
                "download updated_at_unix_ms must be >= created_at_unix_ms".to_owned(),
            ));
        }
        Ok(())
    }
}
