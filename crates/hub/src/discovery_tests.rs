#![allow(clippy::too_many_lines)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::error::Error;
use std::time::Duration;

use yali_core::{
    FitVerdict, GpuDevice, GpuVendor, HardwareProfile, HubModelSummary, HubSearchQuery,
    HubSortOrder, ModelCapability,
};

use crate::brand::{infer_model_brand, is_verified_author};
use crate::browse::HubBrowseOptions;
use crate::client::{HubClient, HubClientConfig};
use crate::family::{
    ModelFamily, canonical_browse_stem, count_hype_tokens, infer_model_family, is_merge_spam,
};
use crate::mock_server::{MockHfServer, MockReply};
use crate::rank::{deduplicate_by_canonical_stem, interleave_browse_results};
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

fn mk(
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
        updated_at: Some("2026-12-06T00:00:00Z".to_owned()),
        parameter_label: Some(params.to_owned()),
        architecture: None,
        capabilities: caps,
        is_verified: is_verified_author(author),
        brand_kind: infer_model_brand(author, name, None),
    }
}

#[test]
fn classifies_canonical_model_families_and_detects_merge_spam() {
    let cases = [
        ("Qwen/Qwen3-8B-GGUF", ModelFamily::Qwen),
        (
            "bartowski/Meta-Llama-3.1-8B-Instruct-GGUF",
            ModelFamily::Llama,
        ),
        ("google/gemma-3-4b-it-GGUF", ModelFamily::Gemma),
        (
            "unsloth/DeepSeek-R1-Distill-Qwen-7B-GGUF",
            ModelFamily::DeepSeek,
        ),
        ("mistralai/Devstral-Small-2505-GGUF", ModelFamily::Mistral),
        ("bartowski/Phi-4-mini-instruct-GGUF", ModelFamily::Phi),
        ("bartowski/c4ai-command-r-v01-GGUF", ModelFamily::CommandR),
        ("bartowski/Yi-Coder-9B-Chat-GGUF", ModelFamily::Yi),
        (
            "HuggingFaceTB/SmolVLM-500M-Instruct-GGUF",
            ModelFamily::SmolLM,
        ),
        ("bartowski/InternVL2_5-8B-GGUF", ModelFamily::InternLM),
        ("alice/CustomModel-7B-GGUF", ModelFamily::Other),
    ];
    for (repo, expected) in cases {
        let s = mk(repo, "7B", 1_000, 10, Vec::new());
        assert_eq!(infer_model_family(&s), expected, "repo={repo}");
    }

    let spam = mk(
        "random/Qwen3-TURBO-HERETIC-UNCENSORED-ABLITERATED-COLD-FUSION-AGI-200x-GGUF",
        "8B",
        500_000,
        900,
        Vec::new(),
    );
    assert!(count_hype_tokens(&spam.display_name) >= 5);
    assert!(is_merge_spam(&spam));
    assert!(!is_merge_spam(&mk(
        "Qwen/Qwen3-8B-GGUF",
        "8B",
        500_000,
        900,
        Vec::new()
    )));
    assert_eq!(
        canonical_browse_stem("Qwen2.5-7B-Instruct-GGUF"),
        canonical_browse_stem("Qwen2.5-7B-Instruct-imatrix-GGUF")
    );
}

#[test]
fn recommendations_cap_family_at_two_prioritize_vram_fit_and_exclude_spam() {
    let hw = rtx_3070_8gb();
    let pool = vec![
        mk(
            "Qwen/Qwen3-4B-GGUF",
            "4B",
            900_000,
            1800,
            vec![ModelCapability::Reasoning],
        ),
        mk(
            "Qwen/Qwen3-8B-GGUF",
            "8B",
            850_000,
            1700,
            vec![ModelCapability::Reasoning],
        ),
        mk(
            "Qwen/Qwen2.5-7B-Instruct-GGUF",
            "7B",
            800_000,
            1600,
            vec![ModelCapability::ToolUse],
        ),
        mk(
            "Qwen/Qwen2.5-Coder-7B-Instruct-GGUF",
            "7B",
            780_000,
            1500,
            vec![ModelCapability::Coding],
        ),
        mk(
            "unsloth/Qwen3-32B-GGUF",
            "32B",
            2_000_000,
            4000,
            vec![ModelCapability::Reasoning],
        ),
        mk(
            "google/gemma-3-27b-it-GGUF",
            "27B",
            1_500_000,
            3000,
            vec![ModelCapability::Vision],
        ),
        mk(
            "google/gemma-3-4b-it-GGUF",
            "4B",
            400_000,
            900,
            vec![ModelCapability::Vision],
        ),
        mk(
            "bartowski/Meta-Llama-3.1-8B-Instruct-GGUF",
            "8B",
            500_000,
            1000,
            vec![ModelCapability::ToolUse],
        ),
        mk(
            "bartowski/Mistral-7B-Instruct-v0.3-GGUF",
            "7B",
            350_000,
            750,
            vec![ModelCapability::ToolUse],
        ),
        mk(
            "unsloth/DeepSeek-R1-Distill-Qwen-7B-GGUF",
            "7B",
            450_000,
            950,
            vec![ModelCapability::Reasoning],
        ),
        mk(
            "bartowski/Phi-4-mini-instruct-GGUF",
            "3.8B",
            280_000,
            620,
            vec![],
        ),
        mk(
            "bartowski/Qwen3-TURBO-HERETIC-UNCENSORED-ABLITERATED-8B-GGUF",
            "8B",
            9_000_000,
            9_999,
            vec![ModelCapability::Coding],
        ),
    ];

    let recs = recommend_models_for_hardware_with_seed(&pool, Some(&hw), 42);
    assert_eq!(recs.len(), 6);
    let mut counts: HashMap<ModelFamily, usize> = HashMap::new();
    for item in &recs {
        assert!(!is_merge_spam(item), "spam leaked into recommendations");
        let q4 = estimate_summary_q4_bytes(item).unwrap_or(u64::MAX);
        assert_eq!(
            FitVerdict::evaluate(&hw, q4, None),
            FitVerdict::FitsInVram,
            "expected 100% VRAM fit, got {} ({:?})",
            item.repo_id,
            item.parameter_label
        );
        *counts.entry(infer_model_family(item)).or_insert(0) += 1;
    }
    assert!(
        counts
            .values()
            .all(|&c| c <= MAX_PER_FAMILY_RECOMMENDATIONS),
        "family cap violated: {counts:?}"
    );
    assert!(
        counts.len() >= 4,
        "expected >= 4 families in recs, got {counts:?}"
    );
    let top3_families: HashSet<ModelFamily> =
        recs.iter().take(3).map(|m| infer_model_family(m)).collect();
    assert_eq!(
        top3_families.len(),
        3,
        "top 3 collapsed recs should span 3 distinct families"
    );
}

#[test]
fn browse_interleaving_prevents_qwen_wall_and_demotes_merge_spam() {
    let mut items = Vec::new();
    for i in 0..8 {
        items.push(mk(
            &format!("Qwen/Qwen3-{i}B-GGUF"),
            "7B",
            900_000 - i * 1000,
            1200,
            vec![],
        ));
    }
    items.push(mk(
        "bartowski/Meta-Llama-3.1-8B-Instruct-GGUF",
        "8B",
        400_000,
        700,
        vec![],
    ));
    items.push(mk("google/gemma-3-4b-it-GGUF", "4B", 380_000, 680, vec![]));
    items.push(mk(
        "mistralai/Mistral-7B-Instruct-v0.3-GGUF",
        "7B",
        350_000,
        650,
        vec![],
    ));
    items.push(mk(
        "unsloth/DeepSeek-R1-Distill-Llama-8B-GGUF",
        "8B",
        340_000,
        640,
        vec![],
    ));
    items.push(mk(
        "bartowski/Phi-4-mini-instruct-GGUF",
        "4B",
        300_000,
        500,
        vec![],
    ));
    items.push(mk(
        "spammer/Qwen3-TURBO-HERETIC-UNCENSORED-AGI-200x-GGUF",
        "8B",
        5_000_000,
        9_000,
        vec![],
    ));

    let interleaved = interleave_browse_results(items, HubSortOrder::Trending, 7);
    assert!(
        is_merge_spam(interleaved.last().unwrap_or_else(|| unreachable!())),
        "merge spam must be demoted to tail"
    );
    let top6_families: HashSet<ModelFamily> =
        interleaved.iter().take(6).map(infer_model_family).collect();
    assert_eq!(
        top6_families.len(),
        6,
        "first round must interleave all 6 distinct families"
    );

    let deduped = deduplicate_by_canonical_stem(vec![
        mk(
            "random-user/Qwen2.5-7B-Instruct-GGUF",
            "7B",
            10_000,
            5,
            vec![],
        ),
        mk("Qwen/Qwen2.5-7B-Instruct-GGUF", "7B", 8_000, 50, vec![]),
        mk(
            "bartowski/Qwen2.5-7B-Instruct-imatrix-GGUF",
            "7B",
            50_000,
            200,
            vec![],
        ),
    ]);
    assert_eq!(deduped.len(), 1);
    assert_eq!(deduped[0].repo_id, "Qwen/Qwen2.5-7B-Instruct-GGUF");
}

#[tokio::test]
async fn category_fanout_caches_browse_and_bypasses_on_refresh() -> Result<(), Box<dyn Error>> {
    let vision_json = serde_json::json!([
        { "id": "google/gemma-3-4b-it-GGUF", "pipeline_tag": "image-text-to-text", "downloads": 300000, "likes": 800, "tags": ["gguf"] },
        { "id": "HuggingFaceTB/SmolVLM-500M-Instruct-GGUF", "pipeline_tag": "image-text-to-text", "downloads": 180000, "likes": 450, "tags": ["gguf"] },
        { "id": "Qwen/Qwen2.5-VL-7B-Instruct-GGUF", "pipeline_tag": "image-text-to-text", "downloads": 500000, "likes": 1200, "tags": ["gguf"] }
    ])
    .to_string();
    let routes = HashMap::from([(
        "/api/models".to_owned(),
        VecDeque::from([MockReply::Json {
            status: "200 OK",
            body: vision_json,
        }]),
    )]);
    let server = MockHfServer::start_routed(routes).await?;
    let client = HubClient::new(HubClientConfig {
        base_url: server.base_url.clone(),
        timeout: Duration::from_secs(5),
        ..HubClientConfig::default()
    })?;

    let vision_q = HubSearchQuery {
        capability: Some(ModelCapability::Vision),
        limit: 48,
        ..HubSearchQuery::default()
    };
    let first = client.search_models(&vision_q, None).await?;
    assert_eq!(first.len(), 3);
    let reqs_after_first = server.recorded().await.len();
    assert!(
        server
            .recorded()
            .await
            .iter()
            .any(|r| r.path.contains("pipeline_tag=image-text-to-text")),
        "Vision browse must query image-text-to-text pipeline_tag"
    );

    let second = client.search_models(&vision_q, None).await?;
    assert_eq!(second.len(), 3);
    assert_eq!(
        server.recorded().await.len(),
        reqs_after_first,
        "second identical browse within TTL should hit memory cache"
    );

    let refreshed = client
        .search_models_with_options(
            &vision_q,
            None,
            HubBrowseOptions {
                refresh_seed: 1,
                bypass_cache: true,
            },
        )
        .await?;
    assert_eq!(refreshed.len(), 3);
    assert!(
        server.recorded().await.len() > reqs_after_first,
        "bypass_cache refresh must hit HF API"
    );
    Ok(())
}
