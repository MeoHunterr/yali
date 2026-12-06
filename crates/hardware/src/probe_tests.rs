use std::error::Error;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use yali_core::{CoreError, GpuVendor, HardwareProbe};

use super::{
    SystemHardwareProbe, parse_macos_vm_stat, parse_proc_meminfo, parse_windows_memory_output,
};
use crate::probe_gpu::{parse_nvidia_smi_csv, probe_drm_gpus};

#[test]
fn proc_meminfo_parses_available_and_legacy_fallback() -> Result<(), Box<dyn Error>> {
    let modern = "\
MemTotal:       33554432 kB
MemFree:         4194304 kB
MemAvailable:   25165824 kB
Buffers:          524288 kB
Cached:         16777216 kB
";
    let (total, avail) = parse_proc_meminfo(modern)?;
    assert_eq!(total, 33_554_432 * 1024);
    assert_eq!(avail, 25_165_824 * 1024);

    let legacy = "\
MemTotal:       16777216 kB
MemFree:         2000000 kB
Buffers:          500000 kB
Cached:          3500000 kB
";
    let (leg_total, leg_avail) = parse_proc_meminfo(legacy)?;
    assert_eq!(leg_total, 16_777_216 * 1024);
    assert_eq!(leg_avail, 6_000_000 * 1024);

    let racy = "MemTotal: 1000 kB\nMemAvailable: 1200 kB\n";
    let (r_total, r_avail) = parse_proc_meminfo(racy)?;
    assert_eq!(r_total, r_avail);

    assert!(matches!(
        parse_proc_meminfo("MemFree: 1024 kB\n"),
        Err(CoreError::Hardware(_))
    ));
    Ok(())
}

#[test]
fn nvidia_smi_csv_parses_multi_gpu_commas_and_skips_na() {
    let csv = "\
NVIDIA GeForce RTX 4090, 24564, 22100
NVIDIA RTX 4000, Ada Generation, 20475, 25000
Orin Integrated, [N/A], [N/A]
";
    let gpus = parse_nvidia_smi_csv(csv);
    assert_eq!(gpus.len(), 2);

    assert_eq!(gpus[0].index, 0);
    assert_eq!(gpus[0].name, "NVIDIA GeForce RTX 4090");
    assert_eq!(gpus[0].vendor, GpuVendor::Nvidia);
    assert_eq!(gpus[0].total_vram_bytes, 24_564 * 1024 * 1024);
    assert_eq!(gpus[0].free_vram_bytes, 22_100 * 1024 * 1024);

    assert_eq!(gpus[1].index, 1);
    assert_eq!(gpus[1].name, "NVIDIA RTX 4000, Ada Generation");
    assert_eq!(gpus[1].total_vram_bytes, 20_475 * 1024 * 1024);
    assert_eq!(gpus[1].free_vram_bytes, gpus[1].total_vram_bytes);
}

#[test]
fn drm_sysfs_detects_amd_vram_and_deduplicates_nvidia() -> Result<(), Box<dyn Error>> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("yali_drm_test_{}_{stamp}", std::process::id()));

    let card0_dev = root.join("card0").join("device");
    fs::create_dir_all(&card0_dev)?;
    fs::write(card0_dev.join("vendor"), "0x1002\n")?;
    fs::write(card0_dev.join("mem_info_vram_total"), "17179869184\n")?;
    fs::write(card0_dev.join("mem_info_vram_used"), "1073741824\n")?;
    fs::write(
        card0_dev.join("uevent"),
        "DRIVER=amdgpu\nPCI_ID=1002:744C\n",
    )?;

    fs::create_dir_all(root.join("card0-DP-1"))?;

    let card1_dev = root.join("card1").join("device");
    fs::create_dir_all(&card1_dev)?;
    fs::write(card1_dev.join("vendor"), "0x10de\n")?;
    fs::write(card1_dev.join("mem_info_vram_total"), "8589934592\n")?;

    let card2_dev = root.join("card2").join("device");
    fs::create_dir_all(&card2_dev)?;
    fs::write(card2_dev.join("vendor"), "0x8086\n")?;

    let deduped = probe_drm_gpus(&root, true);
    let with_nvidia = probe_drm_gpus(&root, false);
    let _ = fs::remove_dir_all(&root);

    assert_eq!(deduped.len(), 1);
    assert_eq!(deduped[0].vendor, GpuVendor::Amd);
    assert_eq!(deduped[0].name, "AMD GPU (1002:744C)");
    assert_eq!(deduped[0].total_vram_bytes, 17_179_869_184);
    assert_eq!(deduped[0].free_vram_bytes, 16_106_127_360);

    assert_eq!(with_nvidia.len(), 2);
    assert_eq!(with_nvidia[1].vendor, GpuVendor::Nvidia);
    Ok(())
}

#[test]
fn windows_and_macos_memory_parsers_handle_expected_formats() -> Result<(), Box<dyn Error>> {
    let ps_csv = "67108864,33554432\r\n";
    let (w_total, w_avail) = parse_windows_memory_output(ps_csv)?;
    assert_eq!(w_total, 67_108_864 * 1024);
    assert_eq!(w_avail, 33_554_432 * 1024);

    let wmic = "\r\nFreePhysicalMemory=8388608\r\nTotalVisibleMemorySize=16777216\r\n";
    let (wm_total, wm_avail) = parse_windows_memory_output(wmic)?;
    assert_eq!(wm_total, 16_777_216 * 1024);
    assert_eq!(wm_avail, 8_388_608 * 1024);

    let vm_stat = "\
Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                              100000.
Pages active:                            200000.
Pages inactive:                           50000.
Pages speculative:                        10000.
";
    let mac_avail = parse_macos_vm_stat(16 * 1024 * 1024 * 1024, vm_stat);
    assert_eq!(mac_avail, 160_000 * 16_384);
    Ok(())
}

#[test]
fn live_host_probe_satisfies_core_invariants() -> Result<(), Box<dyn Error>> {
    let probe = SystemHardwareProbe;
    let profile = probe.probe()?;
    profile.validate()?;
    assert!(profile.total_system_ram_bytes > 0);
    assert!(profile.available_system_ram_bytes <= profile.total_system_ram_bytes);
    assert!(profile.cpu_cores >= 1);
    Ok(())
}

#[cfg(unix)]
#[test]
fn subprocess_probe_enforces_timeout_and_kills_stalled_child() {
    use std::time::{Duration, Instant};

    let start = Instant::now();
    let res = crate::probe_gpu::run_command_stdout_with_timeout(
        "sh",
        &["-c", "exec sleep 10"],
        Duration::from_millis(120),
    );
    assert!(res.is_none());
    assert!(start.elapsed() < Duration::from_secs(2));

    let grandchild_start = Instant::now();
    let grandchild_res = crate::probe_gpu::run_command_stdout_with_timeout(
        "sh",
        &["-c", "sleep 2; echo late"],
        Duration::from_millis(120),
    );
    assert!(grandchild_res.is_none());
    assert!(grandchild_start.elapsed() < Duration::from_secs(1));
}
