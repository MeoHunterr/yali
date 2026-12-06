use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use flate2::Compression;
#[cfg(unix)]
use flate2::write::GzEncoder;
use yali_core::{CoreError, GpuDevice, GpuVendor, HardwareProfile, TargetOs};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::engine_archive::extract_engine_archive_with_limits;
use crate::engine_archive_fs::ArchiveLimits;
use crate::engine_download::{
    parse_expected_asset_sha256, sanitize_asset_filename, sanitize_release_tag,
    validate_github_origin_url,
};
use crate::engine_installer::{EngineInstaller, EngineInstallerConfig, extract_engine_archive};
use crate::mock_server::{MemoryStorage, MockHfServer, MockReply};
use crate::parser::{RawHfLfs, RawHfSibling};
use crate::quants::sibling_to_quant_file;

type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

fn temp_dir(tag: &str) -> Result<std::path::PathBuf, Box<dyn Error + Send + Sync>> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let dir =
        std::env::temp_dir().join(format!("yali-hub-sec-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[test]
fn lfs_oid_with_sha256_prefix_is_preserved_for_verification() {
    let hex = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let sibling = RawHfSibling {
        rfilename: "model-Q4_K_M.gguf".to_owned(),
        size: Some(4096),
        lfs: Some(RawHfLfs {
            size: Some(4096),
            sha256: None,
            oid: Some(format!("sha256:{hex}")),
        }),
    };
    let parsed = sibling_to_quant_file(&sibling);
    assert_eq!(parsed.and_then(|q| q.sha256).as_deref(), Some(hex));
}

#[test]
fn github_origin_and_tag_and_asset_validators_block_supply_chain_abuse() {
    for ok in [
        "https://github.com/ggml-org/llama.cpp/releases/download/b1/a.tar.gz",
        "https://api.github.com/repos/ggml-org/llama.cpp/releases/latest",
        "https://objects.githubusercontent.com/github-production-release-asset/foo",
        "https://release-assets.githubusercontent.com/foo/bar.tar.gz",
    ] {
        assert!(validate_github_origin_url(ok).is_ok(), "should allow {ok}");
    }
    for bad in [
        "http://github.com/ggml-org/llama.cpp/releases/latest",
        "https://evil.example/llama.tar.gz",
        "https://github.com.evil.example/llama.tar.gz",
        "https://github.com@evil.example/llama.tar.gz",
        "http://127.0.0.1:8080/releases/latest",
    ] {
        assert!(
            matches!(
                validate_github_origin_url(bad),
                Err(CoreError::Validation(_))
            ),
            "should reject {bad}"
        );
    }

    assert_eq!(sanitize_release_tag("."), "latest");
    assert_eq!(sanitize_release_tag(".."), "latest");
    assert_eq!(sanitize_release_tag("../.."), "latest");
    assert_eq!(sanitize_release_tag("b8123"), "b8123");

    for bad_name in [
        "../evil.tar.gz",
        "sub/evil.tar.gz",
        "a\\b.zip",
        "CON.tar.gz",
    ] {
        assert!(matches!(
            sanitize_asset_filename(bad_name),
            Err(CoreError::Validation(_))
        ));
    }

    assert!(matches!(
        parse_expected_asset_sha256(None, "a.tar.gz"),
        Err(CoreError::Validation(_))
    ));
    assert!(matches!(
        parse_expected_asset_sha256(Some("md5:1234"), "a.tar.gz"),
        Err(CoreError::Validation(_))
    ));
}

#[test]
fn zip_extractor_enforces_decompression_budget_entry_count_and_symlink_cap() -> TestResult {
    let root = temp_dir("zipbomb")?;

    let bomb_zip = root.join("bomb.zip");
    {
        let mut zw = ZipWriter::new(std::fs::File::create(&bomb_zip)?);
        let zeros = vec![0_u8; 40 * 1024];
        zw.start_file("bin/llama-server", SimpleFileOptions::default())?;
        zw.write_all(&zeros)?;
        zw.start_file("bin/libggml.so", SimpleFileOptions::default())?;
        zw.write_all(&zeros)?;
        zw.finish()?;
    }
    let tight = ArchiveLimits {
        max_entries: 64,
        max_symlink_target_bytes: 4096,
        max_decompressed_bytes: 64 * 1024,
    };
    let res = extract_engine_archive_with_limits(&bomb_zip, "bomb.zip", &root.join("out1"), tight);
    assert!(matches!(res, Err(CoreError::Validation(_))));
    assert!(!root.join("out1").exists());

    let many_zip = root.join("many.zip");
    {
        let mut zw = ZipWriter::new(std::fs::File::create(&many_zip)?);
        for i in 0..513 {
            zw.start_file(format!("f{i}.txt"), SimpleFileOptions::default())?;
            zw.write_all(b"x")?;
        }
        zw.finish()?;
    }
    let res_many = extract_engine_archive(&many_zip, "many.zip", &root.join("out2"));
    assert!(matches!(res_many, Err(CoreError::Validation(_))));

    let big_sym_zip = root.join("bigsym.zip");
    {
        let mut zw = ZipWriter::new(std::fs::File::create(&big_sym_zip)?);
        zw.add_symlink(
            "bin/libevil.so",
            "a".repeat(5000),
            SimpleFileOptions::default(),
        )?;
        zw.finish()?;
    }
    let res_sym = extract_engine_archive(&big_sym_zip, "bigsym.zip", &root.join("out3"));
    assert!(matches!(res_sym, Err(CoreError::Validation(_))));

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[cfg(unix)]
fn build_tar_with_symlinks(path: &std::path::Path, links: &[(&str, &str)]) -> std::io::Result<()> {
    let mut enc = GzEncoder::new(std::fs::File::create(path)?, Compression::fast());
    let mut builder = tar::Builder::new(&mut enc);
    let mut srv = tar::Header::new_gnu();
    srv.set_size(4);
    srv.set_mode(0o755);
    srv.set_cksum();
    builder.append_data(&mut srv, "bin/llama-server", &b"bin!"[..])?;
    for (link_path, target) in links {
        let mut sym = tar::Header::new_gnu();
        sym.set_entry_type(tar::EntryType::Symlink);
        sym.set_size(0);
        sym.set_mode(0o777);
        sym.set_cksum();
        builder.append_link(&mut sym, link_path, target)?;
    }
    builder.finish()?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn tar_extractor_blocks_chained_symlink_depth_collapse_and_indirect_escape() -> TestResult {
    let root = temp_dir("chainsym")?;

    let chain_tar = root.join("chain.tar.gz");
    build_tar_with_symlinks(
        &chain_tar,
        &[
            ("a/b/c/d/hop.so", "../../../../sub"),
            ("a/b/c/d/hop.so/libevil.so", "../../../../../outside.so"),
        ],
    )?;
    assert!(matches!(
        extract_engine_archive(&chain_tar, "chain.tar.gz", &root.join("dest1")),
        Err(CoreError::Validation(_))
    ));
    assert!(!root.join("dest1").exists());

    let indirect_tar = root.join("indirect.tar.gz");
    build_tar_with_symlinks(
        &indirect_tar,
        &[
            ("a/b/dir.so", "../x"),
            ("c/evil.so", "../a/b/dir.so/../../../outside.so"),
        ],
    )?;
    assert!(matches!(
        extract_engine_archive(&indirect_tar, "indirect.tar.gz", &root.join("dest2")),
        Err(CoreError::Validation(_))
    ));
    assert!(!root.join("dest2").exists());

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

fn sample_gpu_profile() -> HardwareProfile {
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

#[tokio::test]
async fn engine_installer_rejects_missing_or_mismatched_sha256_digest() -> TestResult {
    let root = temp_dir("digest")?;
    let payload = Arc::new(b"not-a-valid-tar-but-digest-fails-first".to_vec());
    let asset_path = "/download/llama-b9-bin-ubuntu-vulkan-x64.tar.gz";
    let blob_srv = MockHfServer::start_routed(HashMap::from([(
        asset_path.to_owned(),
        VecDeque::from([MockReply::FullBlobIgnoreRange {
            data: Arc::clone(&payload),
        }]),
    )]))
    .await?;
    let dl_url = format!("{}{asset_path}", blob_srv.base_url);
    let make_rel = |digest: Option<&str>| {
        serde_json::json!({
            "tag_name": "b9",
            "assets": [{ "name": "llama-b9-bin-ubuntu-vulkan-x64.tar.gz", "browser_download_url": dl_url, "size": payload.len(), "digest": digest }]
        })
        .to_string()
    };
    let api_srv = MockHfServer::start_routed(HashMap::from([(
        "/repos/ggml-org/llama.cpp/releases/latest".to_owned(),
        VecDeque::from([
            MockReply::Json {
                status: "200 OK",
                body: make_rel(None),
            },
            MockReply::Json {
                status: "200 OK",
                body: make_rel(Some(
                    "sha256:0000000000000000000000000000000000000000000000000000000000000000",
                )),
            },
        ]),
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
    let gpu = sample_gpu_profile();
    assert!(matches!(
        installer.install(Some(&gpu), None).await,
        Err(CoreError::Validation(_))
    ));
    assert!(matches!(
        installer.install(Some(&gpu), None).await,
        Err(CoreError::Download(msg)) if msg.contains("sha256 mismatch")
    ));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn downloader_refuses_symlink_part_file() -> Result<(), Box<dyn Error>> {
    use crate::client::{HubClient, HubClientConfig};
    use crate::downloader::DownloadManager;
    use crate::downloader_tests::{make_job, wait_for_terminal_state};
    use crate::mock_server::build_valid_gguf_bytes;
    use yali_core::{DownloadId, DownloadState, QuantFile, StorageRepository};

    let root = temp_dir("partlink").map_err(|e| -> Box<dyn Error> { e })?;
    let outside = root.join("outside_secret.txt");
    std::fs::write(&outside, b"keep-me-intact")?;
    let target_dir = root.join("models");
    std::fs::create_dir_all(&target_dir)?;
    std::os::unix::fs::symlink(&outside, target_dir.join("model.gguf.part"))?;

    let payload = build_valid_gguf_bytes(2048);
    let server = MockHfServer::start_routed(HashMap::from([(
        "/Qwen/Qwen2.5-7B-GGUF/resolve/main/model.gguf".to_owned(),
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
    let id = DownloadId::new("dl-symlink-part")?;
    let files = vec![QuantFile {
        filename: "model.gguf".to_owned(),
        size_bytes: payload.len() as u64,
        sha256: None,
    }];
    let _ = manager
        .enqueue(make_job(id.clone(), target_dir, files, false))
        .await?;
    let (failed, _) = wait_for_terminal_state(&mut events, &id).await?;
    assert_eq!(failed.state, DownloadState::Failed);
    assert_eq!(std::fs::read(&outside)?, b"keep-me-intact");

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
