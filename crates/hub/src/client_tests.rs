use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::time::Duration;

use yali_core::{
    FitVerdict, GpuDevice, GpuVendor, HardwareProfile, HubSearchQuery, HubSortOrder,
    ModelCapability,
};

use crate::client::{HubClient, HubClientConfig};
use crate::mock_server::{MockHfServer, MockReply};
use crate::parser::strip_yaml_frontmatter;

const GIB: u64 = 1024 * 1024 * 1024;
const MIB: u64 = 1024 * 1024;

fn sample_gpu_profile(vram_gib: u64, ram_gib: u64) -> HardwareProfile {
    HardwareProfile {
        total_system_ram_bytes: ram_gib * GIB,
        available_system_ram_bytes: ram_gib * GIB,
        cpu_cores: 16,
        gpus: vec![GpuDevice {
            index: 0,
            name: "RTX Test".to_owned(),
            vendor: GpuVendor::Nvidia,
            total_vram_bytes: vram_gib * GIB,
            free_vram_bytes: vram_gib * GIB,
        }],
    }
}

fn cpu_profile(ram_gib: u64) -> HardwareProfile {
    HardwareProfile {
        total_system_ram_bytes: ram_gib * GIB,
        available_system_ram_bytes: ram_gib * GIB,
        cpu_cores: 8,
        gpus: Vec::new(),
    }
}

fn build_search_mock_routes() -> HashMap<String, VecDeque<MockReply>> {
    let page_one = serde_json::json!([
        {
            "id": "bartowski/Qwen2.5-Coder-7B-Instruct-GGUF",
            "author": "bartowski",
            "downloads": 125000,
            "likes": 410,
            "lastModified": "2026-02-10T12:00:00Z",
            "tags": ["gguf", "code", "tool-use"],
            "gguf": { "total": 7615616512_u64, "architecture": "qwen2" }
        },
        {
            "id": "unsloth/DeepSeek-R1-671B-GGUF",
            "downloads": 98000,
            "likes": 920,
            "lastModified": "2026-02-12T08:00:00Z",
            "tags": ["gguf", "reasoning"],
            "gguf": { "total": 671000000000_u64, "architecture": "deepseek2" }
        }
    ])
    .to_string();
    let page_two = serde_json::json!([{
        "id": "bartowski/Qwen2.5-Coder-7B-Instruct-GGUF",
        "downloads": 125000,
        "likes": 410,
        "tags": ["gguf", "code", "tool-use"],
        "gguf": { "total": 7615616512_u64, "architecture": "qwen2" }
    }])
    .to_string();
    HashMap::from([(
        "/api/models".to_owned(),
        VecDeque::from(vec![
            MockReply::Json {
                status: "200 OK",
                body: page_one,
            },
            MockReply::Json {
                status: "200 OK",
                body: page_two,
            },
        ]),
    )])
}

#[tokio::test]
async fn search_models_handles_staff_picks_filters_and_bearer_auth() -> Result<(), Box<dyn Error>> {
    let server = MockHfServer::start_routed(build_search_mock_routes()).await?;
    let client = HubClient::new(HubClientConfig {
        base_url: server.base_url.clone(),
        hf_token: Some("hf_secret_123".to_owned()),
        timeout: Duration::from_secs(5),
        staff_pick_queries: vec!["Qwen2.5-GGUF".to_owned(), "DeepSeek-R1-GGUF".to_owned()],
    })?;

    let laptop_hw = sample_gpu_profile(8, 16);
    let empty_query = HubSearchQuery {
        sort: HubSortOrder::MostLikes,
        limit: 10,
        ..HubSearchQuery::default()
    };
    let all_picks = client.search_models(&empty_query, Some(&laptop_hw)).await?;
    assert_eq!(all_picks.len(), 2);
    assert_eq!(all_picks[0].repo_id, "unsloth/DeepSeek-R1-671B-GGUF");
    assert!(
        all_picks[0]
            .capabilities
            .contains(&ModelCapability::Reasoning)
    );
    assert!(all_picks[1].capabilities.contains(&ModelCapability::Coding));
    assert!(
        all_picks[1]
            .capabilities
            .contains(&ModelCapability::ToolUse)
    );

    let fits_only = HubSearchQuery {
        query: "qwen".to_owned(),
        sort: HubSortOrder::MostDownloads,
        fits_device_only: true,
        capability: Some(ModelCapability::Coding),
        limit: 10,
    };
    let filtered = client.search_models(&fits_only, Some(&laptop_hw)).await?;
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].parameter_label.as_deref(), Some("7B"));

    let recorded = server.recorded().await;
    assert_eq!(recorded.len(), 3);
    for req in &recorded {
        assert_eq!(req.method, "GET");
        assert!(req.path.contains("filter=gguf"));
        assert_eq!(req.header("authorization"), Some("Bearer hf_secret_123"));
    }
    assert!(recorded[2].path.contains("search=qwen"));
    Ok(())
}

async fn spawn_multishard_vision_client() -> Result<(MockHfServer, HubClient), Box<dyn Error>> {
    let repo_json = build_multishard_vision_repo_json();
    let readme_raw = "\u{feff}---\nlicense: apache-2.0\ntags:\n  - gguf\n  - vision\n---\n\n# Qwen2.5-VL\n\nMultimodal GGUF.\n\n---\nFooter rule.\n";
    let routes = HashMap::from([
        (
            "/api/models/Qwen/Qwen2.5-VL-14B-GGUF".to_owned(),
            VecDeque::from(vec![MockReply::Json {
                status: "200 OK",
                body: repo_json,
            }]),
        ),
        (
            "/Qwen/Qwen2.5-VL-14B-GGUF/raw/main/README.md".to_owned(),
            VecDeque::from(vec![MockReply::Text {
                status: "200 OK",
                body: readme_raw.to_owned(),
            }]),
        ),
    ]);
    let server = MockHfServer::start_routed(routes).await?;
    let client = HubClient::new(HubClientConfig {
        base_url: server.base_url.clone(),
        ..HubClientConfig::default()
    })?;
    Ok((server, client))
}

#[tokio::test]
async fn fetch_details_groups_shards_pairs_mmproj_scores_fit_and_cleans_readme()
-> Result<(), Box<dyn Error>> {
    let (_server, client) = spawn_multishard_vision_client().await?;
    let repo = "Qwen/Qwen2.5-VL-14B-GGUF";
    let details = client
        .fetch_model_details(repo, Some(&sample_gpu_profile(12, 32)))
        .await?;
    assert_eq!(details.context_length, Some(32768));
    assert!(
        details
            .summary
            .capabilities
            .contains(&ModelCapability::Vision)
    );
    assert_eq!(
        details.readme_markdown,
        "# Qwen2.5-VL\n\nMultimodal GGUF.\n\n---\nFooter rule."
    );
    assert_eq!(details.quant_options.len(), 2);
    assert_eq!(details.quant_options[0].fit_verdict, FitVerdict::FitsInVram);

    let q4 = &details.quant_options[1];
    assert_eq!(
        (q4.quant_label.as_str(), q4.primary_and_shard_files.len()),
        ("Q4_K_M", 3)
    );
    assert_eq!(
        q4.primary_and_shard_files[0].filename,
        "Qwen2.5-VL-14B-Q4_K_M-00001-of-00003.gguf"
    );
    assert_eq!(
        q4.primary_and_shard_files[2].filename,
        "Qwen2.5-VL-14B-Q4_K_M-00003-of-00003.gguf"
    );
    assert_eq!(
        q4.mmproj_file.as_ref().ok_or("missing")?.filename,
        "mmproj-Qwen2.5-VL-14B-f16.gguf"
    );
    assert_eq!(
        (q4.total_bytes, q4.sha256_hashes.len()),
        ((9 * GIB) + (600 * MIB), 4)
    );
    assert_eq!(q4.fit_verdict, FitVerdict::PartialGpuOffload);

    let cpu = client
        .fetch_model_details(repo, Some(&cpu_profile(32)))
        .await?;
    assert_eq!(
        cpu.quant_options[0].fit_verdict,
        FitVerdict::FitsInSystemRam
    );
    let tiny = client
        .fetch_model_details(repo, Some(&cpu_profile(4)))
        .await?;
    assert_eq!(
        tiny.quant_options[1].fit_verdict,
        FitVerdict::LikelyTooLarge
    );
    Ok(())
}

fn build_multishard_vision_repo_json() -> String {
    let sha_a = "1111111111111111111111111111111111111111111111111111111111111111";
    let sha_b = "2222222222222222222222222222222222222222222222222222222222222222";
    let sha_c = "3333333333333333333333333333333333333333333333333333333333333333";
    let sha_m = "4444444444444444444444444444444444444444444444444444444444444444";
    let sha_s = "5555555555555555555555555555555555555555555555555555555555555555";
    serde_json::json!({
        "id": "Qwen/Qwen2.5-VL-14B-GGUF",
        "author": "Qwen",
        "downloads": 54000,
        "likes": 320,
        "pipeline_tag": "image-text-to-text",
        "tags": ["gguf", "vision"],
        "gguf": { "total": 14_770_033_664_u64, "architecture": "qwen2vl", "context_length": 32768 },
        "siblings": [
            { "rfilename": "README.md", "size": 1024 },
            { "rfilename": "../escape.gguf", "size": 4096 },
            { "rfilename": "Qwen2.5-VL-14B-Q4_K_M-00003-of-00003.gguf", "lfs": { "oid": sha_c, "size": 3 * GIB } },
            { "rfilename": "Qwen2.5-VL-14B-Q4_K_M-00001-of-00003.gguf", "lfs": { "oid": sha_a, "size": 3 * GIB } },
            { "rfilename": "Qwen2.5-VL-14B-Q4_K_M-00002-of-00003.gguf", "lfs": { "oid": sha_b, "size": 3 * GIB } },
            { "rfilename": "Qwen2.5-VL-14B-Q8_0-00001-of-00002.gguf", "lfs": { "oid": sha_a, "size": 8 * GIB } },
            { "rfilename": "Qwen2.5-VL-14B-IQ2_XS.gguf", "lfs": { "oid": sha_s, "size": 4 * GIB } },
            { "rfilename": "mmproj-Qwen2.5-VL-14B-f32.gguf", "lfs": { "oid": sha_m, "size": 1200 * MIB } },
            { "rfilename": "mmproj-Qwen2.5-VL-14B-f16.gguf", "lfs": { "oid": sha_m, "size": 600 * MIB } }
        ]
    })
    .to_string()
}

#[test]
fn strip_yaml_frontmatter_covers_edge_cases() {
    let crlf = "---\r\nlicense: mit\r\n...\r\n\r\nHello world\r\n";
    assert_eq!(strip_yaml_frontmatter(crlf), "Hello world");

    let unclosed_hr = "---\nSection without closing delimiter\n";
    assert_eq!(
        strip_yaml_frontmatter(unclosed_hr),
        "---\nSection without closing delimiter"
    );

    let plain = "# Heading\n\nBody text";
    assert_eq!(strip_yaml_frontmatter(plain), "# Heading\n\nBody text");
}
