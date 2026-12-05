#![forbid(unsafe_code)]

pub mod client;
pub mod downloader;
pub mod error;
pub mod parser;
pub mod quants;
mod transfer;
pub mod verify;

pub use client::{DEFAULT_HUB_BASE_URL, HubClient, HubClientConfig, STAFF_PICK_QUERIES};
pub use downloader::{
    DEFAULT_PROGRESS_INTERVAL, DownloadEvent, DownloadManager, DownloadManagerConfig,
};
pub use error::HubError;
pub use parser::strip_yaml_frontmatter;
pub use quants::{extract_quant_label, parse_shard_filename};

#[cfg(test)]
mod client_tests;
#[cfg(test)]
mod downloader_integrity_tests;
#[cfg(test)]
mod downloader_tests;
#[cfg(test)]
mod mock_server;
