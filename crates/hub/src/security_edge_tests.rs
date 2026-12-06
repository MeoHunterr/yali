use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flate2::Compression;
use flate2::write::GzEncoder;
use yali_core::{CoreError, GpuDevice, GpuVendor, HardwareProfile, TargetOs, validate_repo_id};

use crate::engine_archive::extract_engine_archive_with_limits;
use crate::engine_archive_fs::ArchiveLimits;
#[cfg(unix)]
use crate::engine_installer::extract_engine_archive;
use crate::engine_installer::{EngineInstaller, EngineInstallerConfig};
use crate::mock_server::{MemoryStorage, MockHfServer, MockReply};
use crate::parser::RawHfSibling;
use crate::quants::sibling_to_quant_file;

type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

fn temp_dir(tag: &str) -> Result<std::path::PathBuf, Box<dyn Error + Send + Sync>> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "yali-hub-edge-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn sample_gpu() -> HardwareProfile {
    HardwareProfile {
        total_system_ram_bytes: 16 * 1024 * 1024 * 1024,
        available_system_ram_bytes: 12 * 1024 * 1024 * 1024,
        cpu_cores: 8,
        gpus: vec![GpuDevice {
            index: 0,
            name: "GPU".to_owned(),
            vendor: GpuVendor::Nvidia,
            total_vram_bytes: 8 * 1024 * 1024 * 1024,
            free_vram_bytes: 7 * 1024 * 1024 * 1024,
        }],
    }
}

#[test]
fn multibyte_utf8_hf_filename_does_not_panic_in_quant_parser() {
    for name in ["モデル.txt", "éééé", "日本語テスト.md", "model_日本語.gguf"] {
        let sib = RawHfSibling {
            rfilename: name.to_owned(),
            size: Some(1024),
            lfs: None,
        };
        let parsed = sibling_to_quant_file(&sib);
        if name.ends_with(".gguf") {
            assert!(parsed.is_some());
        } else {
            assert!(parsed.is_none());
        }
    }
    assert!(matches!(
        validate_repo_id("C:/evil"),
        Err(CoreError::Validation(_))
    ));
}

#[test]
fn tar_extractor_blocks_decompression_bomb_in_skipped_non_artifact_entry() -> TestResult {
    let root = temp_dir("tarbomb")?;
    let archive_path = root.join("skipped_bomb.tar.gz");
    {
        let mut enc = GzEncoder::new(std::fs::File::create(&archive_path)?, Compression::fast());
        let mut builder = tar::Builder::new(&mut enc);
        let junk = vec![0_u8; 128 * 1024];
        let mut readme = tar::Header::new_gnu();
        readme.set_size(junk.len() as u64);
        readme.set_mode(0o644);
        readme.set_cksum();
        builder.append_data(&mut readme, "README.md", junk.as_slice())?;

        let mut bin = tar::Header::new_gnu();
        bin.set_size(4);
        bin.set_mode(0o755);
        bin.set_cksum();
        builder.append_data(&mut bin, "bin/llama-server", &b"bin!"[..])?;
        builder.finish()?;
    }

    let tight = ArchiveLimits {
        max_entries: 64,
        max_symlink_target_bytes: 4096,
        max_decompressed_bytes: 64 * 1024,
    };
    let res = extract_engine_archive_with_limits(
        &archive_path,
        "skipped_bomb.tar.gz",
        &root.join("out"),
        tight,
    );
    assert!(
        matches!(res, Err(CoreError::Validation(_))),
        "expected decompression bomb error for oversized skipped tar entry, got: {res:?}"
    );
    assert!(!root.join("out").exists());
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[tokio::test]
async fn engine_installer_blocks_http_302_redirect_to_untrusted_origin() -> TestResult {
    let root = temp_dir("redir")?;
    let asset_path = "/download/llama-b9-bin-ubuntu-vulkan-x64.tar.gz";
    let redirect_srv = MockHfServer::start_routed(HashMap::from([(
        asset_path.to_owned(),
        VecDeque::from([MockReply::Redirect {
            location: "https://evil.example/hijacked.tar.gz".to_owned(),
        }]),
    )]))
    .await?;
    let rel_body = serde_json::json!({
        "tag_name": "b9",
        "assets": [{
            "name": "llama-b9-bin-ubuntu-vulkan-x64.tar.gz",
            "browser_download_url": format!("{}{asset_path}", redirect_srv.base_url),
            "size": 1024,
            "digest": "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        }]
    })
    .to_string();
    let api_srv = MockHfServer::start_routed(HashMap::from([(
        "/repos/ggml-org/llama.cpp/releases/latest".to_owned(),
        VecDeque::from([MockReply::Json {
            status: "200 OK",
            body: rel_body,
        }]),
    )]))
    .await?;

    let installer = EngineInstaller::new(
        EngineInstallerConfig {
            releases_url: format!(
                "{}/repos/ggml-org/llama.cpp/releases/latest",
                api_srv.base_url
            ),
            install_root: root.clone(),
            progress_interval: Duration::from_millis(5),
            verify_timeout: Duration::from_secs(2),
            target_os: TargetOs::Linux,
        },
        Arc::new(MemoryStorage::default()),
    )?;
    let err = installer.install(Some(&sample_gpu()), None).await;
    assert!(
        err.is_err(),
        "expected cross-origin redirect to be rejected"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[cfg(unix)]
#[test]
fn extract_engine_archive_rejects_preexisting_symlink_dest_dir() -> TestResult {
    let root = temp_dir("symdest")?;
    let archive_path = root.join("ok.tar.gz");
    {
        let mut enc = GzEncoder::new(std::fs::File::create(&archive_path)?, Compression::fast());
        let mut builder = tar::Builder::new(&mut enc);
        let mut bin = tar::Header::new_gnu();
        bin.set_size(4);
        bin.set_mode(0o755);
        bin.set_cksum();
        builder.append_data(&mut bin, "bin/llama-server", &b"bin!"[..])?;
        builder.finish()?;
    }
    let victim = root.join("victim");
    std::fs::create_dir_all(&victim)?;
    std::fs::write(victim.join("keep.txt"), b"intact")?;
    let dest_link = root.join("dest");
    std::os::unix::fs::symlink(&victim, &dest_link)?;

    let res = extract_engine_archive(&archive_path, "ok.tar.gz", &dest_link);
    assert!(matches!(res, Err(CoreError::Validation(_))));
    assert_eq!(std::fs::read(victim.join("keep.txt"))?, b"intact");
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn downloader_refuses_symlink_intermediate_parent_directory() -> Result<(), Box<dyn Error>> {
    use crate::client::{HubClient, HubClientConfig};
    use crate::downloader::DownloadManager;
    use crate::downloader_tests::{make_job, wait_for_terminal_state};
    use crate::mock_server::build_valid_gguf_bytes;
    use yali_core::{DownloadId, DownloadState, QuantFile, StorageRepository};

    let root = temp_dir("parentsym").map_err(|e| -> Box<dyn Error> { e })?;
    let outside = root.join("outside");
    std::fs::create_dir_all(&outside)?;
    let target_dir = root.join("models");
    std::fs::create_dir_all(&target_dir)?;
    std::os::unix::fs::symlink(&outside, target_dir.join("sub"))?;

    let payload = build_valid_gguf_bytes(2048);
    let server = MockHfServer::start_routed(HashMap::from([(
        "/Qwen/Qwen2.5-7B-GGUF/resolve/main/sub/model.gguf".to_owned(),
        VecDeque::from([MockReply::FullBlobIgnoreRange {
            data: Arc::new(payload.clone()),
        }]),
    )]))
    .await?;
    let storage: Arc<dyn StorageRepository> = Arc::new(MemoryStorage::default());
    let client = HubClient::new(HubClientConfig {
        base_url: server.base_url.clone(),
        ..HubClientConfig::default()
    })?;
    let manager = DownloadManager::new(client, storage);
    let mut events = manager.subscribe();
    let id = DownloadId::new("dl-symlink-parent")?;
    let files = vec![QuantFile {
        filename: "sub/model.gguf".to_owned(),
        size_bytes: payload.len() as u64,
        sha256: None,
    }];
    let _ = manager
        .enqueue(make_job(id.clone(), target_dir, files, false))
        .await?;
    let (failed, _) = wait_for_terminal_state(&mut events, &id).await?;
    assert_eq!(failed.state, DownloadState::Failed);
    assert!(std::fs::read_dir(&outside)?.next().is_none());

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn hub_parser_ignores_spoofed_author_and_client_redacts_token_and_guards_plaintext_http()
-> TestResult {
    use crate::client::{HubClient, HubClientConfig};
    use crate::http::is_https_or_loopback_http;
    use crate::parser::{RawHfModel, parse_summary_with_fit_hint};

    let raw: RawHfModel = serde_json::from_str(
        r#"{
            "id": "untrusted-attacker/Fake-Llama-3-8B-GGUF",
            "author": "meta-llama",
            "downloads": 500,
            "likes": 10
        }"#,
    )?;
    let (summary, _) = parse_summary_with_fit_hint(&raw)?;
    assert_eq!(summary.author, "untrusted-attacker");
    assert!(!summary.is_verified);

    let cfg = HubClientConfig {
        base_url: "https://huggingface.co".to_owned(),
        hf_token: Some("hf_super_secret_token".to_owned()),
        ..HubClientConfig::default()
    };
    let cfg_dbg = format!("{cfg:?}");
    assert!(!cfg_dbg.contains("hf_super_secret_token"));
    assert!(cfg_dbg.contains("<redacted>"));

    let client = HubClient::new(cfg)?;
    let client_dbg = format!("{client:?}");
    assert!(!client_dbg.contains("hf_super_secret_token"));
    assert!(client_dbg.contains("<redacted>"));

    assert!(is_https_or_loopback_http("https://huggingface.co"));
    assert!(is_https_or_loopback_http("http://127.0.0.1:8080"));
    assert!(is_https_or_loopback_http("http://localhost:8080"));
    assert!(is_https_or_loopback_http("http://[::1]:8080"));
    assert!(!is_https_or_loopback_http("http://huggingface.co"));
    assert!(!is_https_or_loopback_http("http://192.168.1.10:8080"));
    Ok(())
}
