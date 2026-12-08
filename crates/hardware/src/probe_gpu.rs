use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use yali_core::{GpuDevice, GpuVendor};

const BYTES_PER_MIB: u64 = 1024 * 1024;
const SUBPROCESS_PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const SUBPROCESS_POLL_INTERVAL: Duration = Duration::from_millis(15);
const MAX_PROBE_STDOUT_BYTES: u64 = 1024 * 1024;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(crate) fn probe_nvidia_smi() -> Vec<GpuDevice> {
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

pub(crate) fn run_command_stdout(program: &str, args: &[&str]) -> Option<String> {
    run_command_stdout_with_timeout(program, args, SUBPROCESS_PROBE_TIMEOUT)
}

pub(crate) fn run_command_stdout_with_timeout(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    let stdout_pipe = child.stdout.take()?;
    // Drain stdout concurrently with a hard byte cap so a verbose child cannot deadlock on pipe fill.
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout_pipe
            .take(MAX_PROBE_STDOUT_BYTES)
            .read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let bytes = reader.join().ok()?;
                return status.success().then(|| String::from_utf8(bytes).ok())?;
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    // Detach reader instead of joining: a grandchild holding stdout open must not bypass the timeout.
                    return None;
                }
                std::thread::sleep(SUBPROCESS_POLL_INTERVAL);
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}
