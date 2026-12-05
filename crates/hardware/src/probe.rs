use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use yali_core::{
    CoreError, GgufMetadata, GpuDevice, GpuVendor, HardwareProbe, HardwareProfile, OffloadPlan,
};

use crate::HardwareResult;

const BYTES_PER_KIB: u64 = 1024;
const BYTES_PER_MIB: u64 = 1024 * 1024;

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

fn probe_nvidia_smi() -> Vec<GpuDevice> {
    let Some(stdout) = run_command_stdout(
        "nvidia-smi",
        &[
            "--query-gpu=name,memory.total,memory.free",
            "--format=csv,noheader,nounits",
        ],
    ) else {
        return Vec::new();
    };
    parse_nvidia_smi_csv(&stdout)
}

pub(crate) fn parse_nvidia_smi_csv(output: &str) -> Vec<GpuDevice> {
    let mut gpus = Vec::new();
    for line in output.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let mut parts = line.rsplitn(3, ',');
        let (Some(free_str), Some(total_str), Some(name_str)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let (Ok(total_mib), Ok(free_mib)) = (
            total_str.trim().parse::<u64>(),
            free_str.trim().parse::<u64>(),
        ) else {
            continue;
        };
        if total_mib == 0 {
            continue;
        }
        let total_vram_bytes = total_mib.saturating_mul(BYTES_PER_MIB);
        let free_vram_bytes = free_mib.saturating_mul(BYTES_PER_MIB).min(total_vram_bytes);
        let trimmed_name = name_str.trim();
        let name = if trimmed_name.is_empty() {
            "NVIDIA GPU".to_owned()
        } else {
            trimmed_name.to_owned()
        };
        gpus.push(GpuDevice {
            index: u32::try_from(gpus.len()).unwrap_or(u32::MAX),
            name,
            vendor: GpuVendor::Nvidia,
            total_vram_bytes,
            free_vram_bytes,
        });
    }
    gpus
}

pub(crate) fn probe_drm_gpus(drm_root: &Path, skip_nvidia: bool) -> Vec<GpuDevice> {
    let Ok(entries) = fs::read_dir(drm_root) else {
        return Vec::new();
    };

    let mut cards: Vec<(u32, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let file_name = entry.file_name();
            let name = file_name.to_str()?;
            let suffix = name.strip_prefix("card")?;
            if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let card_num = suffix.parse::<u32>().ok()?;
            Some((card_num, entry.path().join("device")))
        })
        .collect();
    cards.sort_by_key(|(num, _)| *num);

    cards
        .into_iter()
        .filter_map(|(card_num, device_dir)| {
            probe_single_drm_device(card_num, &device_dir, skip_nvidia)
        })
        .collect()
}

fn probe_single_drm_device(
    card_num: u32,
    device_dir: &Path,
    skip_nvidia: bool,
) -> Option<GpuDevice> {
    let vendor = read_trimmed(&device_dir.join("vendor"))
        .as_deref()
        .map(parse_pci_vendor)
        .unwrap_or(GpuVendor::Unknown);

    if skip_nvidia && vendor == GpuVendor::Nvidia {
        return None;
    }

    let total_vram_bytes = read_u64_file(&device_dir.join("mem_info_vram_total"))
        .or_else(|| read_u64_file(&device_dir.join("lmem_total_bytes")))
        .filter(|&bytes| bytes > 0)?;

    let used_vram_bytes = read_u64_file(&device_dir.join("mem_info_vram_used")).unwrap_or(0);
    let free_vram_bytes = total_vram_bytes.saturating_sub(used_vram_bytes);
    let name = read_drm_device_name(card_num, device_dir, vendor);

    Some(GpuDevice {
        index: card_num,
        name,
        vendor,
        total_vram_bytes,
        free_vram_bytes,
    })
}

fn read_drm_device_name(card_num: u32, device_dir: &Path, vendor: GpuVendor) -> String {
    if let Some(product) = read_trimmed(&device_dir.join("product_name"))
        && !product.is_empty()
    {
        return product;
    }

    let vendor_label = match vendor {
        GpuVendor::Amd => "AMD",
        GpuVendor::Nvidia => "NVIDIA",
        GpuVendor::Intel => "Intel",
        GpuVendor::Apple => "Apple",
        GpuVendor::Unknown => "Discrete",
    };

    if let Ok(uevent) = fs::read_to_string(device_dir.join("uevent")) {
        for line in uevent.lines() {
            if let Some(pci_id) = line.strip_prefix("PCI_ID=") {
                let pci_id = pci_id.trim();
                if !pci_id.is_empty() {
                    return format!("{vendor_label} GPU ({pci_id})");
                }
            }
        }
    }

    if let Some(dev_id) = read_trimmed(&device_dir.join("device"))
        && !dev_id.is_empty()
    {
        return format!("{vendor_label} GPU ({dev_id})");
    }

    format!("{vendor_label} GPU (card{card_num})")
}

fn parse_pci_vendor(raw: &str) -> GpuVendor {
    match raw.trim().to_ascii_lowercase().as_str() {
        "0x1002" | "0x1022" => GpuVendor::Amd,
        "0x10de" => GpuVendor::Nvidia,
        "0x8086" => GpuVendor::Intel,
        "0x106b" => GpuVendor::Apple,
        _ => GpuVendor::Unknown,
    }
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_owned())
}

fn read_u64_file(path: &Path) -> Option<u64> {
    read_trimmed(path)?.parse::<u64>().ok()
}

fn run_command_stdout(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

#[cfg(test)]
#[path = "probe_tests.rs"]
mod probe_tests;
