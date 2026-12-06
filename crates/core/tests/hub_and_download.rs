use std::collections::BTreeMap;
use std::error::Error;
use std::path::PathBuf;

use yali_core::{
    ApiServerConfig, ApiServerStatus, CoreError, DownloadId, DownloadJob, DownloadState,
    FitVerdict, GpuDevice, GpuVendor, HardwareProfile, HubModelDetails, HubModelSummary,
    HubSearchQuery, HubSortOrder, ModelBrand, ModelCapability, QuantFile, QuantOption,
    validate_relative_filename, validate_repo_id,
};

const GIB: u64 = 1024 * 1024 * 1024;

fn sample_quant_option() -> QuantOption {
    let sha = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789".to_owned();
    QuantOption {
        quant_label: "Q4_K_M".to_owned(),
        primary_and_shard_files: vec![QuantFile {
            filename: "model-Q4_K_M.gguf".to_owned(),
            size_bytes: 4 * GIB,
            sha256: Some(sha.clone()),
        }],
        mmproj_file: None,
        total_bytes: 4 * GIB,
        sha256_hashes: BTreeMap::from([("model-Q4_K_M.gguf".to_owned(), sha)]),
        fit_verdict: FitVerdict::FitsInVram,
        estimated_vram_bytes: 4_800_000_000,
    }
}

#[test]
fn hub_model_details_roundtrip_and_reject_traversal() -> Result<(), Box<dyn Error>> {
    let query = HubSearchQuery {
        query: "qwen".to_owned(),
        sort: HubSortOrder::MostDownloads,
        fits_device_only: true,
        capability: Some(ModelCapability::Coding),
        limit: 20,
    };
    query.validate()?;
    let zero_limit = HubSearchQuery {
        limit: 0,
        ..HubSearchQuery::default()
    };
    assert!(matches!(
        zero_limit.validate(),
        Err(CoreError::Validation(_))
    ));

    let option = sample_quant_option();
    option.validate()?;
    let details = HubModelDetails {
        summary: HubModelSummary {
            repo_id: "Qwen/Qwen2.5-Coder-7B-GGUF".to_owned(),
            author: "Qwen".to_owned(),
            display_name: "Qwen2.5-Coder-7B-GGUF".to_owned(),
            downloads: 10_000,
            likes: 250,
            updated_at: Some("2026-03-01T00:00:00Z".to_owned()),
            parameter_label: Some("7B".to_owned()),
            architecture: Some("qwen2".to_owned()),
            capabilities: vec![ModelCapability::Coding, ModelCapability::ToolUse],
            is_verified: true,
            brand_kind: ModelBrand::Qwen,
        },
        context_length: Some(32768),
        quant_options: vec![option],
        readme_markdown: "# Clean Markdown".to_owned(),
    };
    details.validate()?;
    let encoded = serde_json::to_string(&details)?;
    let decoded: HubModelDetails = serde_json::from_str(&encoded)?;
    assert_eq!(details, decoded);

    let traversal_file = QuantFile {
        filename: "../etc/passwd".to_owned(),
        size_bytes: 128,
        sha256: None,
    };
    assert!(matches!(
        traversal_file.validate(),
        Err(CoreError::Validation(_))
    ));
    Ok(())
}

#[test]
fn download_job_roundtrip_and_fit_verdict_evaluation() -> Result<(), Box<dyn Error>> {
    let option = sample_quant_option();
    let job = DownloadJob::from_quant_option(
        DownloadId::new("job-1")?,
        "Qwen/Qwen2.5-Coder-7B-GGUF",
        &option,
        PathBuf::from("/models/qwen"),
        true,
        1_700_000_000_000,
    )?;
    assert_eq!(job.state, DownloadState::Queued);
    let job_json = serde_json::to_string(&job)?;
    let decoded_job: DownloadJob = serde_json::from_str(&job_json)?;
    assert_eq!(job, decoded_job);

    let gpu_profile = HardwareProfile {
        total_system_ram_bytes: 32 * GIB,
        available_system_ram_bytes: 24 * GIB,
        cpu_cores: 16,
        gpus: vec![GpuDevice {
            index: 0,
            name: "GPU".to_owned(),
            vendor: GpuVendor::Nvidia,
            total_vram_bytes: 12 * GIB,
            free_vram_bytes: 10 * GIB,
        }],
    };
    assert_eq!(
        FitVerdict::evaluate(&gpu_profile, 5 * GIB, None),
        FitVerdict::FitsInVram
    );
    assert_eq!(
        FitVerdict::evaluate(&gpu_profile, 14 * GIB, None),
        FitVerdict::PartialGpuOffload
    );
    assert_eq!(
        FitVerdict::evaluate(&gpu_profile, 40 * GIB, None),
        FitVerdict::LikelyTooLarge
    );

    let cpu_profile = HardwareProfile {
        total_system_ram_bytes: 32 * GIB,
        available_system_ram_bytes: 24 * GIB,
        cpu_cores: 8,
        gpus: Vec::new(),
    };
    assert_eq!(
        FitVerdict::evaluate(&cpu_profile, 8 * GIB, None),
        FitVerdict::FitsInSystemRam
    );
    Ok(())
}

#[test]
fn api_server_defaults_disable_cors_and_hub_validators_block_control_and_windows_reserved() {
    assert!(!ApiServerConfig::default().enable_cors);
    assert!(!ApiServerStatus::default().enable_cors);

    for bad_repo in [
        "Qwen/model\0name",
        "Qwen/model\r\n",
        "Qwen\t/model",
        "CON/model",
        "author/nul",
        "author/COM1.gguf",
        "author/LPT9",
        "author/model.",
        "author/model ",
    ] {
        assert!(
            matches!(validate_repo_id(bad_repo), Err(CoreError::Validation(_))),
            "expected repo_id rejection for {bad_repo:?}"
        );
    }

    for bad_file in [
        "model\0.gguf",
        "model\n.gguf",
        "sub/CON.gguf",
        "NUL",
        "com3.bin",
        "sub/lpt1.gguf",
        "model.gguf.",
        "model.gguf ",
    ] {
        assert!(
            matches!(
                validate_relative_filename(bad_file),
                Err(CoreError::Validation(_))
            ),
            "expected filename rejection for {bad_file:?}"
        );
    }

    assert!(validate_repo_id("Qwen/Qwen2.5-7B-GGUF").is_ok());
    assert!(validate_relative_filename("Q4_K_M/model-Q4_K_M.gguf").is_ok());
}
