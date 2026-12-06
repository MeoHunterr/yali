use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::time::Duration;

use yali_core::{
    GpuDevice, GpuVendor, HardwareProfile, HubSearchQuery, HubSortOrder, ModelCapability,
};

use crate::client::{HubClient, HubClientConfig};
use crate::mock_server::{MockHfServer, MockReply};
use crate::parser::{RawHfModel, parse_summary_with_fit_hint};
use crate::recommend::recommend_models_for_hardware;

const GIB: u64 = 1024 * 1024 * 1024;

fn rtx_3070_profile() -> HardwareProfile {
    HardwareProfile {
        total_system_ram_bytes: 32 * GIB,
        available_system_ram_bytes: 20 * GIB,
        cpu_cores: 16,
        gpus: vec![GpuDevice {
            index: 0,
            name: "NVIDIA GeForce RTX 3070".to_owned(),
            vendor: GpuVendor::Nvidia,
            total_vram_bytes: 8 * GIB,
            free_vram_bytes: 6 * GIB,
        }],
    }
}

#[test]
fn non_chat_asr_embedding_and_reranker_models_never_receive_vision_or_reasoning()
-> Result<(), Box<dyn Error>> {
    let asr: RawHfModel = serde_json::from_value(serde_json::json!({
        "id": "ggml-org/Qwen3-ASR-1.7B-GGUF",
        "pipeline_tag": "automatic-speech-recognition",
        "tags": ["gguf", "automatic-speech-recognition"],
        "gguf": { "architecture": "qwen3vl", "total": 2_031_739_904_u64 },
        "siblings": [
            { "rfilename": "Qwen3-ASR-1.7B-Q8_0.gguf", "size": 2_165_035_232_u64 },
            { "rfilename": "mmproj-Qwen3-ASR-1.7B-BF16.gguf", "size": 641_774_016_u64 }
        ]
    }))?;
    let (asr_summary, _) = parse_summary_with_fit_hint(&asr)?;
    assert!(!asr_summary.capabilities.contains(&ModelCapability::Vision));
    assert!(
        !asr_summary
            .capabilities
            .contains(&ModelCapability::Reasoning)
    );

    let embed: RawHfModel = serde_json::from_value(serde_json::json!({
        "id": "nomic-ai/nomic-embed-text-v1.5-GGUF",
        "pipeline_tag": "feature-extraction",
        "tags": ["gguf", "feature-extraction", "embeddings"],
        "gguf": { "architecture": "nomic-bert" }
    }))?;
    let (embed_summary, _) = parse_summary_with_fit_hint(&embed)?;
    assert!(embed_summary.capabilities.is_empty());

    let rerank: RawHfModel = serde_json::from_value(serde_json::json!({
        "id": "BAAI/bge-reranker-v2-m3-GGUF",
        "pipeline_tag": "text-ranking",
        "tags": ["gguf", "text-ranking"],
        "gguf": { "architecture": "qwen3" }
    }))?;
    let (rerank_summary, _) = parse_summary_with_fit_hint(&rerank)?;
    assert!(rerank_summary.capabilities.is_empty());

    let qwen3_chat: RawHfModel = serde_json::from_value(serde_json::json!({
        "id": "unsloth/Qwen3-0.6B-GGUF",
        "pipeline_tag": "text-generation",
        "tags": ["gguf"],
        "gguf": { "architecture": "qwen3", "total": 600_000_000_u64 }
    }))?;
    let (qwen3_summary, _) = parse_summary_with_fit_hint(&qwen3_chat)?;
    assert!(
        qwen3_summary
            .capabilities
            .contains(&ModelCapability::Reasoning)
    );
    assert!(
        !qwen3_summary
            .capabilities
            .contains(&ModelCapability::Vision)
    );
    Ok(())
}

#[tokio::test]
async fn browse_filters_non_chat_and_preserves_rich_8gb_vram_recommendations()
-> Result<(), Box<dyn Error>> {
    let browse_json = serde_json::json!([
        { "id": "ggml-org/Qwen3-ASR-1.7B-GGUF", "pipeline_tag": "automatic-speech-recognition", "downloads": 900000, "likes": 400, "tags": ["gguf"] },
        { "id": "nomic-ai/nomic-embed-text-v1.5-GGUF", "pipeline_tag": "feature-extraction", "downloads": 800000, "likes": 300, "tags": ["gguf"] },
        { "id": "ggml-org/gemma-3-1b-it-GGUF", "pipeline_tag": "text-generation", "downloads": 576000, "likes": 420, "tags": ["gguf"] },
        { "id": "unsloth/gemma-3-4b-it-GGUF", "pipeline_tag": "image-text-to-text", "downloads": 200000, "likes": 350, "tags": ["gguf"] },
        { "id": "bartowski/Llama-3.2-3B-Instruct-GGUF", "pipeline_tag": "text-generation", "downloads": 182000, "likes": 280, "tags": ["gguf"] },
        { "id": "bartowski/Meta-Llama-3.1-8B-Instruct-GGUF", "pipeline_tag": "text-generation", "downloads": 400000, "likes": 620, "tags": ["gguf"] },
        { "id": "Qwen/Qwen3-VL-8B-Instruct-GGUF", "pipeline_tag": "image-text-to-text", "downloads": 3000000, "likes": 1200, "tags": ["gguf"] },
        { "id": "bartowski/Qwen2.5-7B-Instruct-GGUF", "pipeline_tag": "text-generation", "downloads": 307000, "likes": 510, "tags": ["gguf"] }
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
    let hw = rtx_3070_profile();
    let results = client
        .search_models(
            &HubSearchQuery {
                query: String::new(),
                sort: HubSortOrder::Trending,
                limit: 24,
                ..HubSearchQuery::default()
            },
            Some(&hw),
        )
        .await?;

    assert!(results.iter().all(|m| !m.repo_id.contains("ASR")));
    assert!(results.iter().all(|m| !m.repo_id.contains("embed")));
    let recs = recommend_models_for_hardware(&results, Some(&hw));
    assert!(
        recs.len() >= 4,
        "expected >= 4 chat recommendations for 8 GB GPU, got {}",
        recs.len()
    );
    Ok(())
}
