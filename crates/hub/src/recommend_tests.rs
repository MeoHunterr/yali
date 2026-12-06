use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::time::Duration;

use yali_core::{
    GpuDevice, GpuVendor, HardwareProfile, HubModelSummary, HubSearchQuery, HubSortOrder,
    ModelBrand, ModelCapability,
};

use crate::brand::{infer_model_brand, is_verified_author};
use crate::client::{HubClient, HubClientConfig};
use crate::mock_server::{MockHfServer, MockReply};
use crate::recommend::recommend_models_for_hardware;

const GIB: u64 = 1024 * 1024 * 1024;

fn gpu_hw(vram_gib: u64, ram_gib: u64) -> HardwareProfile {
    HardwareProfile {
        total_system_ram_bytes: ram_gib * GIB,
        available_system_ram_bytes: ram_gib * GIB,
        cpu_cores: 16,
        gpus: vec![GpuDevice {
            index: 0,
            name: "GPU".to_owned(),
            vendor: GpuVendor::Nvidia,
            total_vram_bytes: vram_gib * GIB,
            free_vram_bytes: vram_gib * GIB,
        }],
    }
}

fn cpu_hw(ram_gib: u64) -> HardwareProfile {
    HardwareProfile {
        total_system_ram_bytes: ram_gib * GIB,
        available_system_ram_bytes: ram_gib * GIB,
        cpu_cores: 8,
        gpus: Vec::new(),
    }
}

fn make_summary(
    repo_id: &str,
    params: &str,
    downloads: u64,
    likes: u64,
    caps: Vec<ModelCapability>,
) -> HubModelSummary {
    let (author, name) = repo_id.split_once('/').unwrap_or(("user", repo_id));
    HubModelSummary {
        repo_id: repo_id.to_owned(),
        author: author.to_owned(),
        display_name: name.to_owned(),
        downloads,
        likes,
        updated_at: Some("2026-12-04T00:00:00Z".to_owned()),
        parameter_label: Some(params.to_owned()),
        architecture: None,
        capabilities: caps,
        is_verified: is_verified_author(author),
        brand_kind: infer_model_brand(author, name, None),
    }
}

#[test]
fn verifies_official_labs_maintainers_and_infers_brands() {
    for trusted in [
        "Qwen",
        "qwen",
        "google",
        "meta-llama",
        "deepseek-ai",
        "mistralai",
        "microsoft",
        "ggml-org",
        "unsloth",
        "bartowski",
        "lmstudio-community",
        "nvidia",
        "CohereForAI",
    ] {
        assert!(is_verified_author(trusted), "expected verified: {trusted}");
    }
    assert!(!is_verified_author("random-community-uploader"));

    let cases = [
        ("Qwen", "Qwen3-8B-GGUF", ModelBrand::Qwen),
        ("google", "gemma-3-12b-it-GGUF", ModelBrand::Google),
        ("meta-llama", "Llama-3.3-70B-GGUF", ModelBrand::Meta),
        (
            "lmstudio-community",
            "DeepSeek-R1-8B-GGUF",
            ModelBrand::DeepSeek,
        ),
        ("community", "Mistral-Small-24B-GGUF", ModelBrand::Mistral),
        ("community", "Phi-4-mini-GGUF", ModelBrand::Microsoft),
        ("unsloth", "Qwen3-14B-GGUF", ModelBrand::Unsloth),
        ("ggml-org", "gemma-3-4b-GGUF", ModelBrand::Ggml),
        ("bartowski", "Llama-3.2-3B-GGUF", ModelBrand::Bartowski),
        ("alice", "custom-rp-model-GGUF", ModelBrand::Community),
    ];
    for (author, repo, expected) in cases {
        assert_eq!(infer_model_brand(author, repo, None), expected);
    }
}

#[test]
fn hardware_recommendations_adapt_across_cpu_8gb_and_24gb_vram_profiles() {
    let pool = vec![
        make_summary(
            "Qwen/Qwen2.5-3B-Instruct-GGUF",
            "3B",
            220_000,
            600,
            vec![ModelCapability::ToolUse],
        ),
        make_summary(
            "bartowski/Qwen2.5-Coder-7B-Instruct-GGUF",
            "7B",
            450_000,
            950,
            vec![ModelCapability::Coding],
        ),
        make_summary(
            "google/gemma-3-12b-it-GGUF",
            "12B",
            190_000,
            820,
            vec![ModelCapability::Vision],
        ),
        make_summary(
            "unsloth/Qwen3-32B-GGUF",
            "32B",
            380_000,
            1_400,
            vec![ModelCapability::Reasoning, ModelCapability::Coding],
        ),
        make_summary(
            "random-user/UltraPopular-7B-GGUF",
            "7B",
            9_000_000,
            9_999,
            vec![ModelCapability::Coding],
        ),
    ];

    let cpu_recs = recommend_models_for_hardware(&pool, Some(&cpu_hw(12)));
    assert!(!cpu_recs.is_empty());
    assert_eq!(cpu_recs[0].parameter_label.as_deref(), Some("3B"));
    assert!(cpu_recs.iter().all(|m| m.is_verified));

    let mid_recs = recommend_models_for_hardware(&pool, Some(&gpu_hw(8, 16)));
    assert_eq!(mid_recs[0].parameter_label.as_deref(), Some("7B"));
    assert!(
        mid_recs
            .iter()
            .all(|m| m.parameter_label.as_deref() != Some("32B"))
    );

    let high_recs = recommend_models_for_hardware(&pool, Some(&gpu_hw(24, 64)));
    assert_eq!(high_recs[0].parameter_label.as_deref(), Some("32B"));
}

#[tokio::test]
async fn live_browse_fetches_trending_and_query_prioritizes_verified_first()
-> Result<(), Box<dyn Error>> {
    let browse_json = serde_json::json!([
        { "id": "community-bob/my-qwen-7b-GGUF", "downloads": 50000, "likes": 120, "tags": ["gguf"] },
        { "id": "bartowski/Qwen2.5-7B-GGUF", "downloads": 40000, "likes": 300, "tags": ["gguf"] },
        { "id": "Qwen/Qwen2.5-7B-Instruct-GGUF", "downloads": 30000, "likes": 500, "tags": ["gguf"] }
    ])
    .to_string();
    let routes = HashMap::from([(
        "/api/models".to_owned(),
        VecDeque::from([MockReply::Json {
            status: "200 OK",
            body: browse_json,
        }]),
    )]);
    let server = MockHfServer::start_routed(routes).await?;
    let client = HubClient::new(HubClientConfig {
        base_url: server.base_url.clone(),
        timeout: Duration::from_secs(5),
        ..HubClientConfig::default()
    })?;

    let browse = client
        .search_models(&HubSearchQuery::default(), None)
        .await?;
    assert_eq!(browse.len(), 3);

    let queried = client
        .search_models(
            &HubSearchQuery {
                query: "qwen".to_owned(),
                sort: HubSortOrder::Trending,
                limit: 10,
                ..HubSearchQuery::default()
            },
            None,
        )
        .await?;
    assert_eq!(queried.len(), 3);
    assert_eq!(queried[0].repo_id, "Qwen/Qwen2.5-7B-Instruct-GGUF");
    assert!(queried[0].is_verified);
    assert_eq!(queried[1].repo_id, "bartowski/Qwen2.5-7B-GGUF");
    assert!(queried[1].is_verified);
    assert_eq!(queried[2].repo_id, "community-bob/my-qwen-7b-GGUF");
    assert!(!queried[2].is_verified);
    Ok(())
}
