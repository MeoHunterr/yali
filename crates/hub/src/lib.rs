#![forbid(unsafe_code)]

pub mod brand;
pub mod browse;
pub mod client;
mod client_filter;
pub mod downloader;
mod engine_archive;
mod engine_archive_fs;
mod engine_archive_links;
mod engine_archive_stage;
mod engine_download;
pub mod engine_installer;
mod engine_matcher;
mod engine_runtime_env;
pub mod error;
pub mod family;
mod http;
mod modality;
pub mod parser;
pub mod quants;
pub mod rank;
pub mod recommend;
pub mod recommend_quant;
mod transfer;
mod transfer_io;
pub mod update_check;
pub mod verify;

pub use brand::{VERIFIED_AUTHORS, infer_model_brand, is_verified_author};
pub use browse::{BROWSE_CACHE_TTL, HubBrowseOptions};
pub use client::{
    DEFAULT_HUB_BASE_URL, HubClient, HubClientConfig, MAX_BROWSE_RESULTS, STAFF_PICK_QUERIES,
};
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
pub use family::{
    ModelFamily, canonical_browse_stem, count_hype_tokens, deterministic_rotation_jitter,
    effective_rotation_seed, infer_family_from_parts, infer_model_family, is_merge_spam,
    spam_penalty, utc_day_number,
};
pub use http::YALI_USER_AGENT;
pub use parser::strip_yaml_frontmatter;
pub use quants::{extract_quant_label, parse_shard_filename};
pub use rank::{deduplicate_by_canonical_stem, interleave_browse_results};
pub use recommend::{
    MAX_HARDWARE_RECOMMENDATIONS, MAX_PER_FAMILY_RECOMMENDATIONS, estimate_summary_q4_bytes,
    parse_parameter_billions, pick_default_quant, rank_query_results,
    recommend_models_for_hardware, recommend_models_for_hardware_with_seed,
};
pub use recommend_quant::{RecommendedQuant, recommend_quant_for_hardware};
pub use update_check::{
    AppUpdateCheck, YALI_RELEASES_LATEST_URL, check_latest_app_release,
    check_latest_app_release_at, is_newer_semver,
};

#[cfg(test)]
mod client_schema_tests;
#[cfg(test)]
mod client_tests;
#[cfg(test)]
mod discovery_live_tests;
#[cfg(test)]
mod discovery_tests;
#[cfg(test)]
mod downloader_integrity_tests;
#[cfg(test)]
mod downloader_reliability_tests;
#[cfg(test)]
mod downloader_tests;
#[cfg(test)]
mod engine_installer_tests;
#[cfg(test)]
mod engine_release_tests;
#[cfg(test)]
mod mock_fixtures;
#[cfg(test)]
mod mock_server;
#[cfg(test)]
mod mock_storage;
#[cfg(test)]
mod modality_tests;
#[cfg(test)]
mod recommend_tests;
#[cfg(test)]
mod security_edge_tests;
#[cfg(test)]
mod security_tests;
