use std::collections::HashSet;
use std::error::Error;
use std::time::Duration;

use yali_core::{
    FitVerdict, GpuDevice, GpuVendor, HardwareProfile, HubSearchQuery, HubSortOrder,
    ModelCapability,
};

use crate::client::{HubClient, HubClientConfig};
use crate::family::{ModelFamily, infer_model_family};
use crate::recommend::{
    MAX_PER_FAMILY_RECOMMENDATIONS, estimate_summary_q4_bytes,
    recommend_models_for_hardware_with_seed,
};

const GIB: u64 = 1024 * 1024 * 1024;

fn rtx_3070_8gb() -> HardwareProfile {
    HardwareProfile {
        total_system_ram_bytes: 32 * GIB,
        available_system_ram_bytes: 24 * GIB,
        cpu_cores: 16,
        gpus: vec![GpuDevice {
            index: 0,
            name: "NVIDIA GeForce RTX 3070".to_owned(),
            vendor: GpuVendor::Nvidia,
            total_vram_bytes: 8 * GIB,
            free_vram_bytes: 7_500_000_000,
        }],
    }
}

async fn verify_live_category(
    client: &HubClient,
    hw: &HardwareProfile,
    label: &str,
    cap: Option<ModelCapability>,
) -> Result<(), Box<dyn Error>> {
    let query = HubSearchQuery {
        query: String::new(),
        sort: HubSortOrder::Trending,
        fits_device_only: false,
        capability: cap,
        limit: 48,
    };
    let results = client.search_models(&query, Some(hw)).await?;
    let families: HashSet<ModelFamily> = results.iter().map(infer_model_family).collect();
    eprintln!(
        "[LIVE PROBE] {label}: {} models across {} families ({families:?})",
        results.len(),
        families.len(),
    );
    assert!(
        results.len() >= 12,
        "{label}: expected >= 12 models, got {}",
        results.len()
    );
    assert!(
        families.len() >= 3,
        "{label}: expected >= 3 distinct families, got {families:?}"
    );

    let recs = recommend_models_for_hardware_with_seed(&results, Some(hw), 0);
    let qwen_recs = recs
        .iter()
        .filter(|m| infer_model_family(m) == ModelFamily::Qwen)
        .count();
    eprintln!(
        "[LIVE PROBE] {label} Recommended ({}): {:?}",
        recs.len(),
        recs.iter()
            .map(|m| (&m.repo_id, m.parameter_label.as_deref()))
            .collect::<Vec<_>>()
    );
    assert!(
        qwen_recs <= MAX_PER_FAMILY_RECOMMENDATIONS,
        "{label}: expected <= 2 Qwen models in Recommended, got {qwen_recs}"
    );
    for rec in &recs {
        let q4 = estimate_summary_q4_bytes(rec).unwrap_or(u64::MAX);
        assert_eq!(
            FitVerdict::evaluate(hw, q4, None),
            FitVerdict::FitsInVram,
            "{label}: recommended model {} ({:?}) does not fit in 8 GB RTX 3070 VRAM",
            rec.repo_id,
            rec.parameter_label
        );
    }
    Ok(())
}

#[tokio::test]
#[ignore = "live Hugging Face Hub network probe"]
async fn live_hf_hub_discovery_probe_all_categories() -> Result<(), Box<dyn Error>> {
    let client = HubClient::new(HubClientConfig {
        timeout: Duration::from_secs(25),
        ..HubClientConfig::default()
    })?;
    let hw = rtx_3070_8gb();
    let cases = [
        ("Default", None),
        ("Coding", Some(ModelCapability::Coding)),
        ("Vision", Some(ModelCapability::Vision)),
        ("Reasoning", Some(ModelCapability::Reasoning)),
        ("Tool Use", Some(ModelCapability::ToolUse)),
    ];
    for (label, cap) in cases {
        verify_live_category(&client, &hw, label, cap).await?;
    }
    Ok(())
}
