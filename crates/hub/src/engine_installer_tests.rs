#![allow(clippy::too_many_lines)]

use std::error::Error;
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use yali_core::{CoreError, EngineBackend, GpuDevice, GpuVendor, HardwareProfile, TargetOs};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::engine_installer::{
    GithubReleaseAsset, extract_engine_archive, match_release_asset, sanitize_archive_path,
    sanitize_symlink_target,
};

type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

fn hw_with_gpu(vendor: GpuVendor, name: &str) -> HardwareProfile {
    HardwareProfile {
        total_system_ram_bytes: 32 * 1024 * 1024 * 1024,
        available_system_ram_bytes: 24 * 1024 * 1024 * 1024,
        cpu_cores: 16,
        gpus: vec![GpuDevice {
            index: 0,
            name: name.to_owned(),
            vendor,
            total_vram_bytes: 12 * 1024 * 1024 * 1024,
            free_vram_bytes: 10 * 1024 * 1024 * 1024,
        }],
    }
}

fn cpu_only_hw() -> HardwareProfile {
    HardwareProfile {
        total_system_ram_bytes: 16 * 1024 * 1024 * 1024,
        available_system_ram_bytes: 12 * 1024 * 1024 * 1024,
        cpu_cores: 8,
        gpus: Vec::new(),
    }
}

fn asset(name: &str) -> GithubReleaseAsset {
    GithubReleaseAsset {
        name: name.to_owned(),
        browser_download_url: format!("http://127.0.0.1/download/{name}"),
        size: 1024,
        digest: None,
    }
}

#[test]
fn archive_path_and_symlink_sanitization_blocks_zip_slip() -> TestResult {
    let unsafe_paths = [
        "",
        ".",
        "./",
        "/etc/passwd",
        "\\Windows\\System32\\cmd.exe",
        "C:\\evil\\llama-server.exe",
        "../llama-server",
        "build/bin/../../../etc/shadow",
        "..\\..\\outside.dll",
        "bin/llama\0server",
    ];
    for bad in unsafe_paths {
        assert!(matches!(
            sanitize_archive_path(bad),
            Err(CoreError::Validation(_))
        ));
    }

    assert_eq!(
        sanitize_archive_path("./build/bin/llama-server")?,
        Path::new("build/bin/llama-server")
    );

    let entry = Path::new("build/lib/libllama.so.0");
    assert_eq!(
        sanitize_symlink_target(entry, "libllama.so.0.0.8123")?,
        Path::new("libllama.so.0.0.8123")
    );
    assert_eq!(
        sanitize_symlink_target(entry, "../bin/libggml.so")?,
        Path::new("../bin/libggml.so")
    );

    for bad_link in ["", "/etc/passwd", "../../../outside.so", "C:\\evil.dll"] {
        assert!(matches!(
            sanitize_symlink_target(entry, bad_link),
            Err(CoreError::Validation(_))
        ));
    }
    Ok(())
}

#[test]
fn matches_release_assets_across_linux_and_windows_gpu_profiles() -> TestResult {
    let full_assets = vec![
        asset("llama-b8123-bin-ubuntu-vulkan-x64.tar.gz"),
        asset("llama-b8123-bin-ubuntu-x64.tar.gz"),
        asset("llama-b8123-bin-ubuntu-s390x.tar.gz"),
        asset("cudart-llama-bin-win-cuda-12.4-x64.zip"),
        asset("llama-b8123-bin-win-cuda-12.4-x64.zip"),
        asset("llama-b8123-bin-win-vulkan-x64.zip"),
        asset("llama-b8123-bin-win-avx2-x64.zip"),
        asset("llama-b8123-bin-win-avx512-x64.zip"),
        asset("llama-b8123-bin-win-arm64.zip"),
    ];
    let nvidia = hw_with_gpu(GpuVendor::Nvidia, "RTX 4080");
    let amd = hw_with_gpu(GpuVendor::Amd, "RX 7900 XTX");
    let intel = hw_with_gpu(GpuVendor::Intel, "Arc A770");

    for gpu_hw in [&nvidia, &amd, &intel] {
        let lin = match_release_asset(&full_assets, TargetOs::Linux, Some(gpu_hw), None)?;
        assert_eq!(lin.resolved_backend, EngineBackend::Vulkan);
        assert_eq!(lin.asset.name, "llama-b8123-bin-ubuntu-vulkan-x64.tar.gz");

        let win = match_release_asset(&full_assets, TargetOs::Windows, Some(gpu_hw), None)?;
        assert_eq!(win.resolved_backend, EngineBackend::Vulkan);
        assert_eq!(win.asset.name, "llama-b8123-bin-win-vulkan-x64.zip");
    }

    let lin_cpu = match_release_asset(&full_assets, TargetOs::Linux, Some(&cpu_only_hw()), None)?;
    assert_eq!(lin_cpu.asset.name, "llama-b8123-bin-ubuntu-x64.tar.gz");

    let win_cpu = match_release_asset(
        &full_assets,
        TargetOs::Windows,
        Some(&nvidia),
        Some(EngineBackend::Cpu),
    )?;
    assert_eq!(win_cpu.asset.name, "llama-b8123-bin-win-avx2-x64.zip");

    let without_vulkan: Vec<_> = full_assets
        .into_iter()
        .filter(|a| !a.name.contains("vulkan"))
        .collect();
    let nv_fb = match_release_asset(&without_vulkan, TargetOs::Windows, Some(&nvidia), None)?;
    assert_eq!(nv_fb.resolved_backend, EngineBackend::Cuda);
    assert_eq!(nv_fb.asset.name, "llama-b8123-bin-win-cuda-12.4-x64.zip");

    let amd_fb = match_release_asset(&without_vulkan, TargetOs::Windows, Some(&amd), None)?;
    assert_eq!(amd_fb.resolved_backend, EngineBackend::Cpu);
    assert_eq!(amd_fb.asset.name, "llama-b8123-bin-win-avx2-x64.zip");
    Ok(())
}

#[test]
fn zip_extractor_rejects_traversal_and_extracts_companion_dlls() -> TestResult {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("yali-zip-test-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&root)?;

    let evil_zip = root.join("evil.zip");
    {
        let mut zw = ZipWriter::new(std::fs::File::create(&evil_zip)?);
        zw.start_file("../escaped_payload.dll", SimpleFileOptions::default())?;
        zw.write_all(b"malicious")?;
        zw.finish()?;
    }
    let err = extract_engine_archive(&evil_zip, "evil.zip", &root.join("dest"));
    assert!(matches!(err, Err(CoreError::Validation(_))));
    assert!(!root.join("escaped_payload.dll").exists());

    let valid_zip = root.join("valid-win.zip");
    {
        let mut zw = ZipWriter::new(std::fs::File::create(&valid_zip)?);
        zw.start_file("bin/llama-server.exe", SimpleFileOptions::default())?;
        zw.write_all(b"MZ-server")?;
        zw.start_file("bin/ggml-vulkan.dll", SimpleFileOptions::default())?;
        zw.write_all(b"MZ-vulkan")?;
        zw.start_file("bin/llama-bench.exe", SimpleFileOptions::default())?;
        zw.write_all(b"MZ-unused")?;
        zw.finish()?;
    }
    let clean_dir = root.join("clean");
    let server_bin = extract_engine_archive(&valid_zip, "valid-win.zip", &clean_dir)?;
    assert_eq!(server_bin, clean_dir.join("bin/llama-server.exe"));
    assert!(clean_dir.join("bin/ggml-vulkan.dll").is_file());
    assert!(!clean_dir.join("bin/llama-bench.exe").exists());

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[cfg(unix)]
mod unix_tests {
    use std::collections::{HashMap, VecDeque};
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use flate2::Compression;
    use flate2::write::GzEncoder;
    use yali_core::{EngineInstallPhase, GpuVendor, StorageRepository, TargetOs};

    use super::{TestResult, hw_with_gpu};
    use crate::engine_installer::{EngineInstaller, EngineInstallerConfig};
    use crate::mock_server::{MemoryStorage, MockHfServer, MockReply, sha256_hex};

    fn build_mock_unix_tar_gz(version_text: &str) -> Result<Vec<u8>, std::io::Error> {
        let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
        {
            let mut builder = tar::Builder::new(&mut enc);
            let script = format!("#!/bin/sh\necho \"{version_text}\"\n");
            let mut srv_hdr = tar::Header::new_gnu();
            srv_hdr.set_size(script.len() as u64);
            srv_hdr.set_mode(0o644);
            srv_hdr.set_cksum();
            builder.append_data(&mut srv_hdr, "build/bin/llama-server", script.as_bytes())?;

            let lib_bytes = b"ELF-mock-libllama";
            let mut lib_hdr = tar::Header::new_gnu();
            lib_hdr.set_size(lib_bytes.len() as u64);
            lib_hdr.set_mode(0o644);
            lib_hdr.set_cksum();
            builder.append_data(
                &mut lib_hdr,
                "build/bin/libllama.so.0.0.8123",
                &lib_bytes[..],
            )?;

            let mut sym_hdr = tar::Header::new_gnu();
            sym_hdr.set_entry_type(tar::EntryType::Symlink);
            sym_hdr.set_size(0);
            sym_hdr.set_mode(0o777);
            sym_hdr.set_cksum();
            builder.append_link(
                &mut sym_hdr,
                "build/bin/libllama.so.0",
                "libllama.so.0.0.8123",
            )?;
            builder.finish()?;
        }
        enc.finish()
    }

    async fn start_mock_release_servers(
        archive_bytes: Arc<Vec<u8>>,
    ) -> Result<(MockHfServer, MockHfServer), std::io::Error> {
        let asset_path = "/download/llama-b8123-bin-ubuntu-vulkan-x64.tar.gz";
        let mut blob_routes = HashMap::new();
        blob_routes.insert(
            asset_path.to_owned(),
            VecDeque::from([MockReply::RangeBlob {
                data: Arc::clone(&archive_bytes),
                chunk_size: 128,
                chunk_delay: Duration::from_millis(2),
            }]),
        );
        let blob_server = MockHfServer::start_routed(blob_routes).await?;

        let digest = format!("sha256:{}", sha256_hex(&archive_bytes));
        let release_json = serde_json::json!({
            "tag_name": "b8123",
            "assets": [
                {
                    "name": "llama-b8123-bin-ubuntu-vulkan-x64.tar.gz",
                    "browser_download_url": format!("{}{asset_path}", blob_server.base_url),
                    "size": archive_bytes.len(),
                    "digest": digest
                },
                {
                    "name": "llama-b8123-bin-ubuntu-x64.tar.gz",
                    "browser_download_url": format!("{}/unused.tar.gz", blob_server.base_url),
                    "size": 512,
                    "digest": digest
                }
            ]
        })
        .to_string();

        let mut api_routes = HashMap::new();
        api_routes.insert(
            "/repos/ggml-org/llama.cpp/releases/latest".to_owned(),
            VecDeque::from([MockReply::Json {
                status: "200 OK",
                body: release_json,
            }]),
        );
        let api_server = MockHfServer::start_routed(api_routes).await?;
        Ok((blob_server, api_server))
    }

    #[tokio::test]
    async fn installer_downloads_extracts_chmod_verifies_and_persists_binary_path() -> TestResult {
        let archive_bytes = Arc::new(build_mock_unix_tar_gz("version: 8123 (vulkan)")?);
        let (_blob_srv, api_srv) = start_mock_release_servers(archive_bytes).await?;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let install_root =
            std::env::temp_dir().join(format!("yali-engine-inst-{}-{stamp}", std::process::id()));

        let storage: Arc<dyn StorageRepository> = Arc::new(MemoryStorage::default());
        let installer = EngineInstaller::new(
            EngineInstallerConfig {
                releases_url: format!(
                    "{}/repos/ggml-org/llama.cpp/releases/latest",
                    api_srv.base_url
                ),
                install_root: install_root.clone(),
                progress_interval: Duration::from_millis(1),
                verify_timeout: Duration::from_secs(5),
                target_os: TargetOs::Linux,
            },
            Arc::clone(&storage),
        )?;
        let mut rx = installer.subscribe();
        let gpu_hw = hw_with_gpu(GpuVendor::Amd, "Radeon RX 7800 XT");
        let installed_bin = installer.install(Some(&gpu_hw), None).await?;

        assert!(installed_bin.is_file());
        assert_eq!(
            std::fs::metadata(&installed_bin)?.permissions().mode() & 0o777,
            0o755
        );
        assert!(
            installed_bin
                .parent()
                .ok_or("missing parent")?
                .join("libllama.so.0")
                .exists()
        );
        assert_eq!(
            storage.load_llama_binary_path()?.as_deref(),
            installed_bin.to_str()
        );

        let recorded_api = api_srv.recorded().await;
        assert_eq!(
            (
                recorded_api.len(),
                recorded_api[0].header("user-agent"),
                recorded_api[0].header("accept")
            ),
            (
                1,
                Some(crate::YALI_USER_AGENT),
                Some("application/vnd.github+json")
            )
        );

        let mut phases = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            phases.push(ev.phase);
            if ev.phase == EngineInstallPhase::Completed {
                assert_eq!(ev.version_output.as_deref(), Some("version: 8123 (vulkan)"));
            }
        }
        assert!(
            phases.contains(&EngineInstallPhase::Downloading)
                && phases.contains(&EngineInstallPhase::Completed)
        );
        let _ = std::fs::remove_dir_all(&install_root);
        Ok(())
    }
}
