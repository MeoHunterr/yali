use std::error::Error;

use yali_core::{CoreError, GgufMetadata, GpuDevice, GpuVendor, HardwareProbe, HardwareProfile};
use yali_hardware::{SystemHardwareProbe, plan_offload};

const GIB: u64 = 1024 * 1024 * 1024;
const MIB: u64 = 1024 * 1024;

fn cpu_only_profile() -> HardwareProfile {
    HardwareProfile {
        total_system_ram_bytes: 32 * GIB,
        available_system_ram_bytes: 24 * GIB,
        cpu_cores: 16,
        gpus: Vec::new(),
    }
}

fn single_gpu_profile(vram_bytes: u64) -> HardwareProfile {
    HardwareProfile {
        total_system_ram_bytes: 32 * GIB,
        available_system_ram_bytes: 24 * GIB,
        cpu_cores: 16,
        gpus: vec![GpuDevice {
            index: 0,
            name: "Test Discrete GPU".to_owned(),
            vendor: GpuVendor::Nvidia,
            total_vram_bytes: vram_bytes,
            free_vram_bytes: vram_bytes,
        }],
    }
}

fn model_14b_q4() -> GgufMetadata {
    GgufMetadata {
        architecture: "qwen2".to_owned(),
        parameter_count: 14_770_033_664,
        quantization: "Q4_K_M".to_owned(),
        block_count: 48,
        context_length: 32_768,
        file_size_bytes: 9 * GIB,
        kv_head_count: None,
        kv_key_length: None,
        kv_value_length: None,
    }
}

fn model_7b_q4() -> GgufMetadata {
    GgufMetadata {
        architecture: "llama".to_owned(),
        parameter_count: 7_500_000_000,
        quantization: "Q4_K_M".to_owned(),
        block_count: 32,
        context_length: 8_192,
        file_size_bytes: 4_400 * MIB,
        kv_head_count: None,
        kv_key_length: None,
        kv_value_length: None,
    }
}

#[test]
fn cpu_only_profile_offloads_zero_layers() -> Result<(), Box<dyn Error>> {
    let profile = cpu_only_profile();
    let model = model_7b_q4();
    let plan = plan_offload(&profile, &model, 4096)?;
    plan.validate()?;

    assert_eq!(plan.n_gpu_layers, 0);
    assert_eq!(plan.total_layers, 33);
    assert_eq!(plan.estimated_vram_bytes, 0);
    assert!(!plan.fits_entirely_in_vram);
    Ok(())
}

#[test]
fn vram_8gb_vs_16gb_plans_partial_and_full_offload_for_14b() -> Result<(), Box<dyn Error>> {
    let model = model_14b_q4();
    let profile_8gb = single_gpu_profile(8 * GIB);
    let profile_16gb = single_gpu_profile(16 * GIB);

    let plan_8gb = plan_offload(&profile_8gb, &model, 8192)?;
    let plan_16gb = plan_offload(&profile_16gb, &model, 8192)?;
    plan_8gb.validate()?;
    plan_16gb.validate()?;

    assert!(plan_8gb.n_gpu_layers > 0);
    assert!(plan_8gb.n_gpu_layers < model.block_count + 1);
    assert!(!plan_8gb.fits_entirely_in_vram);
    assert!(plan_8gb.estimated_vram_bytes <= 8 * GIB - 512 * MIB);

    assert_eq!(plan_16gb.n_gpu_layers, model.block_count + 1);
    assert!(plan_16gb.fits_entirely_in_vram);
    assert!(plan_16gb.n_gpu_layers > plan_8gb.n_gpu_layers);
    assert!(plan_16gb.estimated_vram_bytes <= 16 * GIB - 512 * MIB);
    Ok(())
}

#[test]
fn vram_8gb_fits_compact_7b_q4_at_4k_context() -> Result<(), Box<dyn Error>> {
    let model = model_7b_q4();
    let profile_8gb = single_gpu_profile(8 * GIB);

    let plan = plan_offload(&profile_8gb, &model, 4096)?;
    plan.validate()?;

    assert_eq!(plan.n_gpu_layers, 33);
    assert_eq!(plan.total_layers, 33);
    assert!(plan.fits_entirely_in_vram);
    assert!(plan.estimated_vram_bytes <= 8 * GIB - 512 * MIB);
    Ok(())
}

#[test]
fn context_scaling_and_headroom_reservation_prevent_vram_overcommit() -> Result<(), Box<dyn Error>>
{
    let model = model_7b_q4();
    let profile_8gb = single_gpu_profile(8 * GIB);

    let short_ctx = plan_offload(&profile_8gb, &model, 2048)?;
    let huge_ctx = plan_offload(&profile_8gb, &model, 65_536)?;
    assert!(short_ctx.n_gpu_layers >= huge_ctx.n_gpu_layers);
    assert!(!huge_ctx.fits_entirely_in_vram);

    let tight_gpu = single_gpu_profile(512 * MIB);
    let zero_plan = plan_offload(&tight_gpu, &model, 4096)?;
    assert_eq!(zero_plan.n_gpu_layers, 0);
    assert_eq!(zero_plan.estimated_vram_bytes, 0);
    Ok(())
}

#[test]
fn trait_dispatch_and_validation_reject_invalid_inputs() -> Result<(), Box<dyn Error>> {
    let probe: &dyn HardwareProbe = &SystemHardwareProbe;
    let profile = single_gpu_profile(16 * GIB);
    let model = model_7b_q4();

    let plan = probe.plan_offload(&profile, &model, 4096)?;
    assert!(plan.fits_entirely_in_vram);

    assert!(matches!(
        probe.plan_offload(&profile, &model, 0),
        Err(CoreError::Validation(_))
    ));
    Ok(())
}
