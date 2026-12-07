#![allow(clippy::too_many_lines)]

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use yali::coordinator_resync::resync_registered_models;
use yali::coordinator_scan::scan_and_import_folder;
use yali_core::{
    BackendKind, FitVerdict, GpuDevice, GpuVendor, HardwareProfile, ModelDescriptor, QuantFile,
    QuantOption,
};
use yali_hub::recommend_quant_for_hardware;
use yali_storage::SqliteRepository;

fn sandbox_root() -> anyhow::Result<PathBuf> {
    if let Ok(explicit) = std::env::var("YALI_P25_SANDBOX_DIR")
        && !explicit.trim().is_empty()
    {
        let dir = PathBuf::from(explicit);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        return Ok(dir);
    }
    let dir = std::env::temp_dir().join(format!("yali_p25_verify_ci_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn host_models_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let dir = PathBuf::from(home).join(".local/share/yali/models");
    dir.is_dir().then_some(dir)
}

fn rtx_3070_8gb_profile() -> HardwareProfile {
    HardwareProfile {
        total_system_ram_bytes: 32 * 1024 * 1024 * 1024,
        available_system_ram_bytes: 24 * 1024 * 1024 * 1024,
        cpu_cores: 8,
        gpus: vec![GpuDevice {
            index: 0,
            name: "NVIDIA GeForce RTX 3070".to_owned(),
            vendor: GpuVendor::Nvidia,
            total_vram_bytes: 8 * 1024 * 1024 * 1024,
            free_vram_bytes: 7_500_000_000,
        }],
    }
}

fn quant_opt(label: &str, size_gb: f64, verdict: FitVerdict, est_vram: u64) -> QuantOption {
    let total_bytes = (size_gb * 1_000_000_000.0) as u64;
    QuantOption {
        quant_label: label.to_owned(),
        primary_and_shard_files: vec![QuantFile {
            filename: format!("model-{label}.gguf"),
            size_bytes: total_bytes,
            sha256: None,
        }],
        mmproj_file: None,
        total_bytes,
        sha256_hashes: BTreeMap::new(),
        fit_verdict: verdict,
        estimated_vram_bytes: est_vram,
    }
}

fn assert_no_standalone_mmproj_registered(models: &[ModelDescriptor]) {
    for model in models {
        let fname = Path::new(&model.location)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        assert!(
            !fname.contains("mmproj"),
            "standalone mmproj must never be registered as primary model: {}",
            model.location
        );
    }
}

#[tokio::test]
async fn live_sandbox_resync_folder_scan_and_rtx3070_quant_recommendation() -> anyhow::Result<()> {
    let root = sandbox_root()?;
    let db_path = root.join("yali.db");
    let repo = SqliteRepository::connect(&db_path).await?;
    let hw = rtx_3070_8gb_profile();

    if let Some(real_models) = host_models_dir() {
        let asr_dir = real_models.join("ggml-org--Qwen3-ASR-1.7B-GGUF");
        let asr_gguf = asr_dir.join("Qwen3-ASR-1.7B-Q8_0.gguf");
        let asr_mmproj = asr_dir.join("mmproj-Qwen3-ASR-1.7B-BF16.gguf");
        if asr_gguf.is_file() && asr_mmproj.is_file() {
            let legacy = ModelDescriptor {
                id: "ggml-org/Qwen3-ASR-1.7B-GGUF:Q8_0".to_owned(),
                display_name: "Qwen3-ASR-1.7B-GGUF".to_owned(),
                backend: BackendKind::LlamaServerLocal,
                location: asr_gguf.to_string_lossy().into_owned(),
                gguf: None,
                supports_vision: true,
                mmproj_path: Some(asr_mmproj.to_string_lossy().into_owned()),
                supports_reasoning: true,
            };
            repo.upsert_model(&legacy).await?;

            let mut models = repo.list_models().await?;
            let mut offloads = HashMap::new();
            let resync =
                resync_registered_models(&repo, &mut models, &mut offloads, Some(&hw)).await;
            assert_eq!(resync.updated, 1);
            let fixed = repo
                .get_model(&legacy.id)
                .await?
                .ok_or_else(|| anyhow::anyhow!("missing resynced Qwen3-ASR model"))?;
            assert!(
                !fixed.supports_vision,
                "audio-only Qwen3-ASR must flip supports_vision to false"
            );
            assert!(
                !fixed.supports_reasoning,
                "non-chat Qwen3-ASR must flip supports_reasoning to false"
            );
            eprintln!(
                "[P25-CHECK-1] Resync fixed {} -> supports_vision={}, supports_reasoning={}",
                fixed.id, fixed.supports_vision, fixed.supports_reasoning
            );
        }

        let mut offloads = HashMap::new();
        let scan1 = scan_and_import_folder(&repo, &mut offloads, Some(&hw), &real_models, 4096)
            .await
            .map_err(anyhow::Error::msg)?;
        let all_models = repo.list_models().await?;
        assert!(
            scan1.imported >= 1,
            "expected at least 1 valid GGUF imported"
        );
        assert_no_standalone_mmproj_registered(&all_models);

        let scan2 = scan_and_import_folder(&repo, &mut offloads, Some(&hw), &real_models, 4096)
            .await
            .map_err(anyhow::Error::msg)?;
        assert_eq!(scan2.imported, 0, "second scan must skip all duplicates");
        assert!(scan2.skipped_duplicates >= all_models.len());
        eprintln!(
            "[P25-CHECK-2] Scan 1 imported={}, dup={}, invalid={}; Scan 2 imported={}, dup={}; total_db_models={}",
            scan1.imported,
            scan1.skipped_duplicates,
            scan1.skipped_invalid,
            scan2.imported,
            scan2.skipped_duplicates,
            all_models.len()
        );
    }

    let options_7b = vec![
        quant_opt("UD-IQ2_XXS", 2.5, FitVerdict::FitsInVram, 3_100_000_000),
        quant_opt("Q4_K_M", 4.8, FitVerdict::FitsInVram, 5_600_000_000),
        quant_opt("Q5_K_M", 5.6, FitVerdict::FitsInVram, 6_400_000_000),
        quant_opt("Q6_K", 6.3, FitVerdict::FitsInVram, 7_000_000_000),
        quant_opt("Q8_0", 8.5, FitVerdict::PartialGpuOffload, 7_100_000_000),
    ];
    let rec = recommend_quant_for_hardware(&options_7b, Some(&hw))
        .ok_or_else(|| anyhow::anyhow!("expected a recommended quant"))?;
    assert_eq!(rec.quant_label, "Q6_K");
    assert_eq!(rec.fit_verdict, FitVerdict::FitsInVram);
    assert_eq!(rec.fit_badge, "Full GPU offload");
    eprintln!(
        "[P25-CHECK-3] RTX 3070 8GB recommended {} ({}) — {}",
        rec.quant_label, rec.fit_badge, rec.reason
    );

    if std::env::var("YALI_P25_SANDBOX_DIR").is_err() {
        let _ = fs::remove_dir_all(&root);
    }
    Ok(())
}
