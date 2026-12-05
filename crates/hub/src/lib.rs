#![forbid(unsafe_code)]

pub mod client;
pub mod downloader;
mod engine_archive;
pub mod engine_installer;
mod engine_matcher;
pub mod error;
mod http;
pub mod parser;
pub mod quants;
mod transfer;
pub mod verify;

pub use client::{DEFAULT_HUB_BASE_URL, HubClient, HubClientConfig, STAFF_PICK_QUERIES};
pub use downloader::{
    DEFAULT_PROGRESS_INTERVAL, DownloadEvent, DownloadManager, DownloadManagerConfig,
};
pub use engine_installer::{
    DEFAULT_LLAMA_RELEASES_LATEST_URL, DEFAULT_LLAMA_RELEASES_LIST_URL, EngineInstaller,
    EngineInstallerConfig, GithubRelease, GithubReleaseAsset, MatchedReleaseAsset,
    extract_engine_archive, match_release_asset, sanitize_archive_path, sanitize_symlink_target,
    select_release_asset, verify_llama_server_binary,
};
pub use error::HubError;
pub use http::YALI_USER_AGENT;
pub use parser::strip_yaml_frontmatter;
pub use quants::{extract_quant_label, parse_shard_filename};

#[cfg(test)]
mod client_schema_tests;
#[cfg(test)]
mod client_tests;
#[cfg(test)]
mod downloader_integrity_tests;
#[cfg(test)]
mod downloader_tests;
#[cfg(test)]
mod engine_installer_tests;
#[cfg(test)]
mod engine_release_tests;
#[cfg(test)]
mod mock_server;
#[cfg(test)]
mod mock_storage;
