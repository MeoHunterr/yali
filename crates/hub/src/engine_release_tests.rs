use std::error::Error;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use yali_core::{CoreError, EngineBackend, GpuDevice, GpuVendor, HardwareProfile, TargetOs};

use crate::engine_installer::{
    GithubRelease, GithubReleaseAsset, match_release_asset, select_release_asset,
};
use crate::engine_matcher::{build_companion_library_search_path, companion_library_env_key};

type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

fn gpu_hw(vendor: GpuVendor, name: &str) -> HardwareProfile {
    HardwareProfile {
        total_system_ram_bytes: 32 * 1024 * 1024 * 1024,
        available_system_ram_bytes: 24 * 1024 * 1024 * 1024,
        cpu_cores: 16,
        gpus: vec![GpuDevice {
            index: 0,
            name: name.to_owned(),
            vendor,
            total_vram_bytes: 16 * 1024 * 1024 * 1024,
            free_vram_bytes: 14 * 1024 * 1024 * 1024,
        }],
    }
}

fn asset(name: &str) -> GithubReleaseAsset {
    GithubReleaseAsset {
        name: name.to_owned(),
        browser_download_url: format!("http://127.0.0.1/download/{name}"),
        size: 2048,
        digest: None,
    }
}

#[test]
fn matches_real_llama_cpp_ubuntu_win_macos_tar_and_zip_assets() -> TestResult {
    let real_b5120_assets = vec![
        asset("llama-b5120-bin-ubuntu-vulkan-x64.tar.gz"),
        asset("llama-b5120-bin-ubuntu-x64.zip"),
        asset("llama-b5120-bin-ubuntu-rocm-6.4-x64.tar.gz"),
        asset("cudart-llama-bin-win-cuda-12.4-x64.zip"),
        asset("llama-b5120-bin-win-vulkan-x64.zip"),
        asset("llama-b5120-bin-win-cuda-12.4-x64.zip"),
        asset("llama-b5120-bin-win-cpu-x64.zip"),
        asset("llama-b5120-bin-win-arm64.zip"),
        asset("llama-b5120-bin-macos-arm64.zip"),
        asset("llama-b5120-xcframework.zip"),
    ];
    let amd = gpu_hw(GpuVendor::Amd, "Radeon RX 7900 GRE");

    let lin_vk = match_release_asset(&real_b5120_assets, TargetOs::Linux, Some(&amd), None)?;
    assert_eq!(lin_vk.resolved_backend, EngineBackend::Vulkan);
    assert_eq!(
        lin_vk.asset.name,
        "llama-b5120-bin-ubuntu-vulkan-x64.tar.gz"
    );

    let lin_cpu = match_release_asset(
        &real_b5120_assets,
        TargetOs::Linux,
        Some(&amd),
        Some(EngineBackend::Cpu),
    )?;
    assert_eq!(lin_cpu.resolved_backend, EngineBackend::Cpu);
    assert_eq!(lin_cpu.asset.name, "llama-b5120-bin-ubuntu-x64.zip");

    let win_vk = match_release_asset(&real_b5120_assets, TargetOs::Windows, Some(&amd), None)?;
    assert_eq!(win_vk.asset.name, "llama-b5120-bin-win-vulkan-x64.zip");
    let win_cpu = match_release_asset(
        &real_b5120_assets,
        TargetOs::Windows,
        None,
        Some(EngineBackend::Cpu),
    )?;
    assert_eq!(win_cpu.asset.name, "llama-b5120-bin-win-cpu-x64.zip");
    let mac_cpu = match_release_asset(&real_b5120_assets, TargetOs::MacOs, None, None)?;
    assert_eq!(mac_cpu.asset.name, "llama-b5120-bin-macos-arm64.zip");
    Ok(())
}

#[test]
fn rejects_incompatible_linux_distros_archs_and_cudart_only_zips() -> TestResult {
    let amd = gpu_hw(GpuVendor::Amd, "Radeon RX 7900 GRE");
    let plain_win = vec![
        asset("cudart-llama-bin-win-cuda-12.4-x64.zip"),
        asset("LLAMA-B5120-WIN-BIN-X64.ZIP"),
    ];
    let matched_plain = match_release_asset(&plain_win, TargetOs::Windows, None, None)?;
    assert_eq!(matched_plain.asset.name, "LLAMA-B5120-WIN-BIN-X64.ZIP");

    let excluded_only = vec![
        asset("llama-b5120-bin-ubuntu-s390x.tar.gz"),
        asset("llama-b5120-bin-linux-openeuler-x86_64.tar.gz"),
        asset("llama-b5120-bin-linux-arm64.tar.gz"),
        asset("llama-b5120-bin-linux-aarch64.tar.gz"),
        asset("llama-b5120-bin-ubuntu-rocm-6.4-x64.tar.gz"),
        asset("llama-b5120-bin-ubuntu-sycl-x64.tar.gz"),
        asset("llama-b5120-bin-macos-x64.zip"),
        asset("llama-b5120-bin-win-x64.zip"),
    ];
    assert!(matches!(
        match_release_asset(&excluded_only, TargetOs::Linux, Some(&amd), None),
        Err(CoreError::NotFound { entity, id })
            if entity == "engine_release_asset" && id == "linux/auto"
    ));
    Ok(())
}

#[test]
fn select_release_asset_falls_back_when_newest_release_is_mid_upload() -> TestResult {
    let amd = gpu_hw(GpuVendor::Amd, "Radeon RX 7800 XT");
    let releases = vec![
        GithubRelease {
            tag_name: "b5122-draft".to_owned(),
            draft: true,
            assets: vec![asset("llama-b5122-bin-ubuntu-vulkan-x64.tar.gz")],
        },
        GithubRelease {
            tag_name: "b5121".to_owned(),
            draft: false,
            assets: Vec::new(),
        },
        GithubRelease {
            tag_name: "b5120".to_owned(),
            draft: false,
            assets: vec![
                asset("llama-b5120-bin-ubuntu-vulkan-x64.tar.gz"),
                asset("llama-b5120-bin-ubuntu-x64.zip"),
            ],
        },
    ];

    let (chosen_rel, matched) = select_release_asset(&releases, TargetOs::Linux, Some(&amd), None)?;
    assert_eq!(chosen_rel.tag_name, "b5120");
    assert_eq!(matched.resolved_backend, EngineBackend::Vulkan);
    assert_eq!(
        matched.asset.name,
        "llama-b5120-bin-ubuntu-vulkan-x64.tar.gz"
    );

    let partial_ci = vec![
        GithubRelease {
            tag_name: "b5121".to_owned(),
            draft: false,
            assets: vec![
                asset("llama-b5121-bin-macos-arm64.zip"),
                asset("llama-b5121-bin-ubuntu-x64.zip"),
            ],
        },
        GithubRelease {
            tag_name: "b5120".to_owned(),
            draft: false,
            assets: vec![asset("llama-b5120-bin-ubuntu-vulkan-x64.tar.gz")],
        },
    ];
    let (chosen_vk_rel, matched_vk) =
        select_release_asset(&partial_ci, TargetOs::Linux, Some(&amd), None)?;
    assert_eq!(chosen_vk_rel.tag_name, "b5120");
    assert_eq!(matched_vk.resolved_backend, EngineBackend::Vulkan);
    Ok(())
}

#[test]
fn companion_library_env_prepends_bin_dir_and_strips_appimage_mount() -> TestResult {
    assert_eq!(
        companion_library_env_key(TargetOs::Linux),
        "LD_LIBRARY_PATH"
    );
    assert_eq!(companion_library_env_key(TargetOs::Windows), "PATH");
    assert_eq!(
        companion_library_env_key(TargetOs::MacOs),
        "DYLD_LIBRARY_PATH"
    );

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("yali-hub-libenv-{}-{stamp}", std::process::id()));
    let bin_dir = root.join("bin");
    let appdir = root.join("mount_Yali");
    let external = root.join("opt/vulkan/lib");
    std::fs::create_dir_all(&bin_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin_dir, std::fs::Permissions::from_mode(0o755))?;
    }

    let existing = std::env::join_paths([appdir.join("usr/lib"), external.clone()])?;
    let search = build_companion_library_search_path(
        &bin_dir.join("llama-server"),
        Some(&existing),
        Some(appdir.as_os_str()),
    )
    .ok_or("missing search path")?;
    let dirs: Vec<PathBuf> = std::env::split_paths(&search).collect();
    assert_eq!(dirs, vec![bin_dir.clone(), external.clone()]);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin_dir, std::fs::Permissions::from_mode(0o775))?;
        let untrusted = build_companion_library_search_path(
            &bin_dir.join("llama-server"),
            Some(&existing),
            Some(appdir.as_os_str()),
        )
        .ok_or("missing fallback search path")?;
        let untrusted_dirs: Vec<PathBuf> = std::env::split_paths(&untrusted).collect();
        assert_eq!(untrusted_dirs, vec![external]);
    }

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[cfg(unix)]
mod unix_fallback_tests {
    use std::collections::{HashMap, VecDeque};
    use std::sync::Arc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use flate2::Compression;
    use flate2::write::GzEncoder;
    use yali_core::{GpuVendor, StorageRepository, TargetOs};

    use super::{TestResult, gpu_hw};
    use crate::engine_installer::{EngineInstaller, EngineInstallerConfig};
    use crate::mock_server::{MemoryStorage, MockHfServer, MockReply, sha256_hex};

    fn build_split_lib_tar_gz() -> Result<Vec<u8>, std::io::Error> {
        let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
        {
            let mut builder = tar::Builder::new(&mut enc);
            let script = concat!(
                "#!/bin/sh\n",
                "first_dir=\"${LD_LIBRARY_PATH%%:*}\"\n",
                "[ -f \"$first_dir/libggml-vulkan.so\" ] && [ -f \"$first_dir/libllama.so.0\" ] || exit 42\n",
                "echo \"version: 5120 (ubuntu-vulkan)\"\n"
            );
            let mut srv_hdr = tar::Header::new_gnu();
            srv_hdr.set_size(script.len() as u64);
            srv_hdr.set_mode(0o644);
            srv_hdr.set_cksum();
            builder.append_data(&mut srv_hdr, "bin/llama-server", script.as_bytes())?;

            for (path, body) in [
                ("lib/libllama.so.0.0.5120", &b"ELF-libllama"[..]),
                ("lib/libggml-vulkan.so", &b"ELF-ggml-vulkan"[..]),
            ] {
                let mut hdr = tar::Header::new_gnu();
                hdr.set_size(body.len() as u64);
                hdr.set_mode(0o644);
                hdr.set_cksum();
                builder.append_data(&mut hdr, path, body)?;
            }

            let mut sym_hdr = tar::Header::new_gnu();
            sym_hdr.set_entry_type(tar::EntryType::Symlink);
            sym_hdr.set_size(0);
            sym_hdr.set_mode(0o777);
            sym_hdr.set_cksum();
            builder.append_link(&mut sym_hdr, "lib/libllama.so.0", "libllama.so.0.0.5120")?;
            builder.finish()?;
        }
        enc.finish()
    }

    async fn start_fallback_servers(
        archive_bytes: Arc<Vec<u8>>,
    ) -> Result<(MockHfServer, MockHfServer), std::io::Error> {
        let asset_path = "/download/llama-b5120-bin-ubuntu-vulkan-x64.tar.gz";
        let mut blob_routes = HashMap::new();
        blob_routes.insert(
            asset_path.to_owned(),
            VecDeque::from([MockReply::RangeBlob {
                data: Arc::clone(&archive_bytes),
                chunk_size: 256,
                chunk_delay: Duration::ZERO,
            }]),
        );
        let blob_srv = MockHfServer::start_routed(blob_routes).await?;

        let digest = format!("sha256:{}", sha256_hex(&archive_bytes));
        let list_body = serde_json::json!([
            { "tag_name": "b5121", "assets": [] },
            {
                "tag_name": "b5120",
                "assets": [{
                    "name": "llama-b5120-bin-ubuntu-vulkan-x64.tar.gz",
                    "browser_download_url": format!("{}{asset_path}", blob_srv.base_url),
                    "size": archive_bytes.len(),
                    "digest": digest
                }]
            }
        ])
        .to_string();

        let mut api_routes = HashMap::new();
        api_routes.insert(
            "/repos/ggml-org/llama.cpp/releases/latest".to_owned(),
            VecDeque::from([MockReply::Json {
                status: "200 OK",
                body: "{\"tag_name\":\"b5121\",\"assets\":[]}".to_owned(),
            }]),
        );
        api_routes.insert(
            "/repos/ggml-org/llama.cpp/releases".to_owned(),
            VecDeque::from([MockReply::Json {
                status: "200 OK",
                body: list_body,
            }]),
        );
        let api_srv = MockHfServer::start_routed(api_routes).await?;
        Ok((blob_srv, api_srv))
    }

    #[tokio::test]
    async fn installer_falls_back_to_releases_list_and_colocates_companion_so() -> TestResult {
        let archive_bytes = Arc::new(build_split_lib_tar_gz()?);
        let (_blob_srv, api_srv) = start_fallback_servers(archive_bytes).await?;

        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let install_root =
            std::env::temp_dir().join(format!("yali-fallback-inst-{}-{stamp}", std::process::id()));
        let storage: Arc<dyn StorageRepository> = Arc::new(MemoryStorage::default());
        let installer = EngineInstaller::new(
            EngineInstallerConfig {
                releases_url: format!(
                    "{}/repos/ggml-org/llama.cpp/releases/latest",
                    api_srv.base_url
                ),
                install_root: install_root.clone(),
                progress_interval: Duration::from_millis(5),
                verify_timeout: Duration::from_secs(5),
                target_os: TargetOs::Linux,
            },
            Arc::clone(&storage),
        )?;

        let hw = gpu_hw(GpuVendor::Nvidia, "RTX 4070 Super");
        let bin = installer.install(Some(&hw), None).await?;
        assert!(bin.is_file());
        let bin_dir = bin.parent().ok_or("missing bin parent")?;
        assert!(bin_dir.join("libggml-vulkan.so").exists());
        assert!(bin_dir.join("libllama.so.0").exists());
        let recorded = api_srv.recorded().await;
        assert_eq!(recorded.len(), 2);
        assert_eq!(
            recorded[1].path,
            "/repos/ggml-org/llama.cpp/releases?per_page=5"
        );

        let _ = std::fs::remove_dir_all(&install_root);
        Ok(())
    }
}
