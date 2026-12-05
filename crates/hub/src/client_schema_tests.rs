use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::time::Duration;

use yali_core::{CoreError, HubSearchQuery, HubSortOrder, ModelCapability};

use crate::client::{HubClient, HubClientConfig};
use crate::http::YALI_USER_AGENT;
use crate::mock_server::{MockHfServer, MockReply};

fn live_captured_hf_models_fixture() -> String {
    serde_json::json!([
        {
            "_id": "6b10ebf3aeef5d8f199c2c47",
            "id": "unsloth/Qwen4-35B-A3B-GGUF",
            "author": "unsloth",
            "gated": false,
            "lastModified": "2026-12-04T05:25:36.000Z",
            "likes": 1685,
            "trendingScore": 1536,
            "private": false,
            "sha": "85a51187d937d87d799be9a10fa30732ee31432c",
            "downloads": 7423061,
            "tags": ["gguf", "unsloth", "qwen", "image-text-to-text", "conversational"],
            "pipeline_tag": "image-text-to-text",
            "modelId": "unsloth/Qwen4-35B-A3B-GGUF",
            "siblings": [
                { "rfilename": ".gitattributes" },
                { "rfilename": "UD-Q4_K_M/Qwen4-35B-A3B-UD-Q4_K_M-00001-of-00002.gguf" },
                { "rfilename": "mmproj-BF16.gguf" }
            ]
        },
        {
            "_id": "6b05bc141cc89aec613fe5c5",
            "id": "meta-llama/Llama-3.3-70B-Instruct-GGUF",
            "author": "meta-llama",
            "gated": "manual",
            "lastModified": null,
            "likes": null,
            "downloads": null,
            "tags": ["gguf", "tool-use"],
            "gguf": {
                "total": 70600000000.0,
                "architecture": "llama",
                "context_length": 131072,
                "chat_template": [
                    { "name": "default", "template": "{{ tool_calls }}" }
                ]
            },
            "siblings": null
        },
        {
            "modelId": "google/gemma-3-12b-it-GGUF",
            "gated": "auto",
            "downloads": 42000,
            "likes": 910,
            "lastModified": "2026-12-02T10:00:00.000Z",
            "tags": ["gguf", "vision"]
        }
    ])
    .to_string()
}

#[tokio::test]
async fn decodes_gzip_real_hf_fixture_with_polymorphic_gated_and_nullable_fields()
-> Result<(), Box<dyn Error>> {
    let routes = HashMap::from([(
        "/api/models".to_owned(),
        VecDeque::from([MockReply::GzipJson {
            status: "200 OK",
            body: live_captured_hf_models_fixture(),
        }]),
    )]);
    let server = MockHfServer::start_routed(routes).await?;
    let client = HubClient::new(HubClientConfig {
        base_url: server.base_url.clone(),
        timeout: Duration::from_secs(5),
        ..HubClientConfig::default()
    })?;

    let results = client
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

    assert_eq!(results.len(), 3);
    assert_eq!(results[0].repo_id, "unsloth/Qwen4-35B-A3B-GGUF");
    assert!(results[0].capabilities.contains(&ModelCapability::Vision));
    assert_eq!(results[1].repo_id, "meta-llama/Llama-3.3-70B-Instruct-GGUF");
    assert_eq!((results[1].downloads, results[1].likes), (0, 0));
    assert!(results[1].capabilities.contains(&ModelCapability::ToolUse));
    assert_eq!(results[2].repo_id, "google/gemma-3-12b-it-GGUF");
    assert!(results[2].capabilities.contains(&ModelCapability::Vision));

    let recorded = server.recorded().await;
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].header("user-agent"), Some(YALI_USER_AGENT));
    assert!(recorded[0].path.contains("sort=trendingScore"));
    assert!(!recorded[0].path.contains("sort=trending&"));
    assert!(!recorded[0].path.contains("direction=-1"));
    assert!(recorded[0].path.contains("filter=gguf"));
    assert!(recorded[0].path.contains("full=true"));
    Ok(())
}

#[tokio::test]
async fn sort_orders_map_to_expected_hf_query_parameters() -> Result<(), Box<dyn Error>> {
    let routes = HashMap::from([(
        "/api/models".to_owned(),
        VecDeque::from([MockReply::Json {
            status: "200 OK",
            body: "[]".to_owned(),
        }]),
    )]);
    let server = MockHfServer::start_routed(routes).await?;
    let client = HubClient::new(HubClientConfig {
        base_url: server.base_url.clone(),
        timeout: Duration::from_secs(5),
        ..HubClientConfig::default()
    })?;

    let cases = [
        (HubSortOrder::Trending, "sort=trendingScore", false),
        (
            HubSortOrder::MostDownloads,
            "sort=downloads&direction=-1",
            true,
        ),
        (HubSortOrder::MostLikes, "sort=likes&direction=-1", true),
        (
            HubSortOrder::RecentlyUpdated,
            "sort=lastModified&direction=-1",
            true,
        ),
    ];
    for (sort, expected, _) in cases {
        let _ = client
            .search_models(
                &HubSearchQuery {
                    query: "llama".to_owned(),
                    sort,
                    limit: 5,
                    ..HubSearchQuery::default()
                },
                None,
            )
            .await?;
        let recorded = server.recorded().await;
        let last = recorded.last().ok_or("missing request")?;
        assert!(
            last.path.contains(expected),
            "expected {expected} in {}",
            last.path
        );
    }
    Ok(())
}

#[tokio::test]
async fn reports_http_status_snippet_and_exact_serde_decode_error() -> Result<(), Box<dyn Error>> {
    let routes = HashMap::from([(
        "/api/models".to_owned(),
        VecDeque::from([
            MockReply::Json {
                status: "400 Bad Request",
                body: r#"{"error":"Invalid sort parameter"}"#.to_owned(),
            },
            MockReply::Json {
                status: "200 OK",
                body: r#"{"unexpected_root_object": true}"#.to_owned(),
            },
        ]),
    )]);
    let server = MockHfServer::start_routed(routes).await?;
    let client = HubClient::new(HubClientConfig {
        base_url: server.base_url.clone(),
        timeout: Duration::from_secs(5),
        ..HubClientConfig::default()
    })?;
    let q = HubSearchQuery {
        query: "test".to_owned(),
        limit: 5,
        ..HubSearchQuery::default()
    };

    let http_err = client
        .search_models(&q, None)
        .await
        .err()
        .ok_or("expected 400")?;
    assert!(matches!(http_err, CoreError::Hub(_)));
    let msg = http_err.to_string();
    assert!(msg.contains("400") && msg.contains("Invalid sort parameter"));

    let decode_err = client
        .search_models(&q, None)
        .await
        .err()
        .ok_or("expected decode error")?;
    assert!(matches!(decode_err, CoreError::Serialization(_)));
    let decode_msg = decode_err.to_string();
    assert!(decode_msg.contains("invalid type: map, expected a sequence"));
    assert!(decode_msg.contains("unexpected_root_object"));
    Ok(())
}
