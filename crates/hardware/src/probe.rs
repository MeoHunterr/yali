use std::fs;
use std::path::Path;

use yali_core::{CoreError, GgufMetadata, HardwareProbe, HardwareProfile, OffloadPlan};

use crate::HardwareResult;
use crate::probe_gpu::{probe_drm_gpus, probe_nvidia_smi, run_command_stdout};

const BYTES_PER_KIB: u64 = 1024;

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemHardwareProbe;

impl HardwareProbe for SystemHardwareProbe {
    fn probe(&self) -> Result<HardwareProfile, CoreError> {
        let cpu_cores = std::thread::available_parallelism()
            .map(|count| u32::try_from(count.get()).unwrap_or(u32::MAX))
            .unwrap_or(1)
            .max(1);

        let (total_system_ram_bytes, available_system_ram_bytes) = probe_system_memory()?;

        let mut gpus = probe_nvidia_smi();
        if std::env::consts::OS == "linux" || Path::new("/sys/class/drm").is_dir() {
            let drm_gpus = probe_drm_gpus(Path::new("/sys/class/drm"), !gpus.is_empty());
            gpus.extend(drm_gpus);
        }
        for (idx, gpu) in gpus.iter_mut().enumerate() {
            gpu.index = u32::try_from(idx).unwrap_or(u32::MAX);
        }

        let profile = HardwareProfile {
            total_system_ram_bytes,
            available_system_ram_bytes,
            cpu_cores,
            gpus,
        };
        profile.validate()?;
        Ok(profile)
    }

    fn plan_offload(
        &self,
        profile: &HardwareProfile,
        metadata: &GgufMetadata,
        context_length: u32,
    ) -> Result<OffloadPlan, CoreError> {
        crate::planner::plan_offload(profile, metadata, context_length)
    }
}

fn probe_system_memory() -> HardwareResult<(u64, u64)> {
    match std::env::consts::OS {
        "linux" => {
            let contents = fs::read_to_string("/proc/meminfo").map_err(|err| {
                CoreError::Hardware(format!("failed to read /proc/meminfo: {err}"))
            })?;
            parse_proc_meminfo(&contents)
        }
        "windows" => probe_windows_memory(),
        "macos" => probe_macos_memory(),
        _ => {
            if let Ok(contents) = fs::read_to_string("/proc/meminfo") {
                return parse_proc_meminfo(&contents);
            }
            probe_macos_memory().or_else(|_| probe_windows_memory())
        }
    }
}

pub(crate) fn parse_proc_meminfo(contents: &str) -> HardwareResult<(u64, u64)> {
    let mut mem_total = None;
    let mut mem_available = None;
    let mut mem_free = 0_u64;
    let mut buffers = 0_u64;
    let mut cached = 0_u64;

    for line in contents.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let Some(val_str) = rest.split_whitespace().next() else {
            continue;
        };
        let Ok(kib) = val_str.parse::<u64>() else {
            continue;
        };
        let bytes = kib.saturating_mul(BYTES_PER_KIB);
        match key.trim() {
            "MemTotal" => mem_total = Some(bytes),
            "MemAvailable" => mem_available = Some(bytes),
            "MemFree" => mem_free = bytes,
            "Buffers" => buffers = bytes,
            "Cached" => cached = bytes,
            _ => {}
        }
    }

    let total = mem_total.filter(|&v| v > 0).ok_or_else(|| {
        CoreError::Hardware("missing or zero MemTotal in /proc/meminfo".to_owned())
    })?;
    // Kernel counters in /proc/meminfo are sampled non-atomically, so clamp to `total`.
    let available = mem_available
        .unwrap_or_else(|| mem_free.saturating_add(buffers).saturating_add(cached))
        .min(total);
    Ok((total, available))
}

fn probe_windows_memory() -> HardwareResult<(u64, u64)> {
    for shell in ["powershell", "pwsh"] {
        if let Some(output) = run_command_stdout(
            shell,
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$o = Get-CimInstance Win32_OperatingSystem; \"$($o.TotalVisibleMemorySize),$($o.FreePhysicalMemory)\"",
            ],
        ) && let Ok(mem) = parse_windows_memory_output(&output)
        {
            return Ok(mem);
        }
    }

    if let Some(output) = run_command_stdout(
        "wmic",
        &[
            "OS",
            "get",
            "FreePhysicalMemory,TotalVisibleMemorySize",
            "/Value",
        ],
    ) {
        return parse_windows_memory_output(&output);
    }

    Err(CoreError::Hardware(
        "failed to query Windows system memory".to_owned(),
    ))
}

pub(crate) fn parse_windows_memory_output(output: &str) -> HardwareResult<(u64, u64)> {
    let mut total_kib = None;
    let mut free_kib = None;

    for line in output.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some((key, val)) = line.split_once('=') {
            match key.trim() {
                "TotalVisibleMemorySize" => total_kib = val.trim().parse::<u64>().ok(),
                "FreePhysicalMemory" => free_kib = val.trim().parse::<u64>().ok(),
                _ => {}
            }
        } else if let Some((total_str, free_str)) = line.split_once(',') {
            total_kib = total_str.trim().parse::<u64>().ok();
            free_kib = free_str.trim().parse::<u64>().ok();
        }
    }

    let total = total_kib
        .filter(|&v| v > 0)
        .map(|v| v.saturating_mul(BYTES_PER_KIB))
        .ok_or_else(|| CoreError::Hardware("missing Windows TotalVisibleMemorySize".to_owned()))?;
    let available = free_kib
        .unwrap_or(0)
        .saturating_mul(BYTES_PER_KIB)
        .min(total);
    Ok((total, available))
}

fn probe_macos_memory() -> HardwareResult<(u64, u64)> {
    let total_out = run_command_stdout("sysctl", &["-n", "hw.memsize"])
        .ok_or_else(|| CoreError::Hardware("failed to run sysctl hw.memsize".to_owned()))?;
    let total = total_out
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|&v| v > 0)
        .ok_or_else(|| CoreError::Hardware("invalid hw.memsize output".to_owned()))?;

    let available = run_command_stdout("vm_stat", &[])
        .map(|vm_out| parse_macos_vm_stat(total, &vm_out))
        .unwrap_or(total / 2);
    Ok((total, available))
}

pub(crate) fn parse_macos_vm_stat(total_bytes: u64, vm_stat_output: &str) -> u64 {
    let mut page_size = 4096_u64;
    let mut reclaimable_pages = 0_u64;

    for line in vm_stat_output.lines() {
        if let Some(after) = line.split("page size of ").nth(1)
            && let Some(num_str) = after.split_whitespace().next()
            && let Ok(parsed) = num_str.parse::<u64>()
            && parsed > 0
        {
            page_size = parsed;
            continue;
        }
        let Some((key, raw_val)) = line.split_once(':') else {
            continue;
        };
        let cleaned = raw_val.trim().trim_end_matches('.');
        let Ok(pages) = cleaned.parse::<u64>() else {
            continue;
        };
        if matches!(
            key.trim(),
            "Pages free" | "Pages inactive" | "Pages speculative"
        ) {
            reclaimable_pages = reclaimable_pages.saturating_add(pages);
        }
    }

    reclaimable_pages.saturating_mul(page_size).min(total_bytes)
}

#[cfg(test)]
#[path = "probe_tests.rs"]
mod probe_tests;
