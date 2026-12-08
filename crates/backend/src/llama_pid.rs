#[cfg(target_os = "linux")]
use std::path::Path;
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

#[cfg(target_os = "linux")]
pub(crate) fn read_pid_exe_name(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    if let Ok(raw) = std::fs::read(format!("/proc/{pid}/cmdline"))
        && let Some(arg0) = raw.split(|&b| b == 0).next()
        && !arg0.is_empty()
        && let Ok(arg0_str) = std::str::from_utf8(arg0)
        && let Some(base) = Path::new(arg0_str).file_name().and_then(|n| n.to_str())
        && !base.is_empty()
    {
        return Some(base.to_owned());
    }
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn read_pid_exe_name(_pid: u32) -> Option<String> {
    None
}

#[cfg(target_os = "linux")]
fn verify_pid_exe_name(pid: u32, expected: &str) -> bool {
    if let Ok(raw) = std::fs::read(format!("/proc/{pid}/cmdline"))
        && let Some(arg0) = raw.split(|&b| b == 0).next()
        && !arg0.is_empty()
    {
        return std::str::from_utf8(arg0)
            .ok()
            .and_then(|s| Path::new(s).file_name())
            .and_then(|n| n.to_str())
            .is_some_and(|base| base == expected);
    }
    let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm")) else {
        return false;
    };
    let expected_comm: String = expected.chars().take(15).collect();
    comm.trim() == expected_comm
}

#[cfg(target_os = "linux")]
pub(crate) fn is_pid_alive_owned(pid: u32, expected_exe_name: Option<&str>) -> bool {
    use std::os::unix::fs::MetadataExt;

    if pid == 0 {
        return false;
    }
    let proc_dir = format!("/proc/{pid}");
    let Ok(meta) = std::fs::metadata(&proc_dir) else {
        return false;
    };
    // SAFETY: `geteuid` is an infallible POSIX syscall with no preconditions.
    #[allow(unsafe_code)]
    let euid = unsafe { libc::geteuid() };
    if meta.uid() != euid {
        return false;
    }
    let Ok(stat) = std::fs::read_to_string(format!("{proc_dir}/stat")) else {
        return false;
    };
    let Some(after_comm) = stat.rsplit_once(')') else {
        return false;
    };
    if after_comm.1.trim_start().starts_with('Z') {
        return false;
    }
    match expected_exe_name.map(str::trim).filter(|s| !s.is_empty()) {
        Some(expected) => verify_pid_exe_name(pid, expected),
        None => true,
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
pub(crate) fn is_pid_alive_owned(pid: u32, expected_exe_name: Option<&str>) -> bool {
    let Ok(raw_pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    if raw_pid <= 0 {
        return false;
    }
    // SAFETY: `kill(pid, 0)` performs an existence/permission check without delivering a signal.
    #[allow(unsafe_code)]
    let alive = unsafe { libc::kill(raw_pid, 0) == 0 };
    if !alive {
        return false;
    }
    match expected_exe_name.map(str::trim).filter(|s| !s.is_empty()) {
        Some(expected) => verify_bsd_pid_exe_name(pid, expected),
        None => true,
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
fn verify_bsd_pid_exe_name(pid: u32, expected: &str) -> bool {
    let Ok(out) = std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "comm="])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let trimmed = raw.trim();
    std::path::Path::new(trimmed)
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|base| base == expected)
}

#[cfg(not(unix))]
pub(crate) fn is_pid_alive_owned(pid: u32, _expected_exe_name: Option<&str>) -> bool {
    pid > 0
}

#[cfg(unix)]
pub(crate) fn signal_pid_sync(pid: u32, sig: i32) {
    if let Ok(raw_pid) = libc::pid_t::try_from(pid)
        && raw_pid > 0
    {
        // SAFETY: `raw_pid` is strictly positive and validated against current user ownership.
        #[allow(unsafe_code)]
        unsafe {
            let _ = libc::kill(raw_pid, sig);
        }
    }
}

#[cfg(unix)]
async fn is_pid_alive_owned_async(pid: u32, expected_exe_name: Option<String>) -> bool {
    tokio::task::spawn_blocking(move || is_pid_alive_owned(pid, expected_exe_name.as_deref()))
        .await
        .unwrap_or(false)
}

#[cfg(unix)]
pub(crate) async fn terminate_pid(pid: u32, expected_exe_name: Option<&str>, timeout: Duration) {
    let expected = expected_exe_name.map(str::to_owned);
    if !is_pid_alive_owned_async(pid, expected.clone()).await {
        return;
    }
    signal_pid_sync(pid, libc::SIGTERM);
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if !is_pid_alive_owned_async(pid, expected.clone()).await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    if is_pid_alive_owned_async(pid, expected.clone()).await {
        signal_pid_sync(pid, libc::SIGKILL);
    }
    let kill_deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < kill_deadline && is_pid_alive_owned_async(pid, expected.clone()).await {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(not(unix))]
fn safe_windows_imagename_filter(expected_exe_name: Option<&str>) -> Option<String> {
    let raw = expected_exe_name?.trim();
    if raw.is_empty()
        || !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return None;
    }
    let name = if raw.to_ascii_lowercase().ends_with(".exe") {
        raw.to_owned()
    } else {
        format!("{raw}.exe")
    };
    Some(format!("IMAGENAME eq {name}"))
}

#[cfg(not(unix))]
pub(crate) async fn terminate_pid(pid: u32, expected_exe_name: Option<&str>, timeout: Duration) {
    let _ = timeout;
    if pid == 0 {
        return;
    }
    let mut cmd = tokio::process::Command::new("taskkill");
    if let Some(filter) = safe_windows_imagename_filter(expected_exe_name) {
        cmd.args(["/FI", &filter]);
    }
    cmd.args(["/PID", &pid.to_string(), "/F"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let _ = cmd.status().await;
}

#[cfg(unix)]
pub(crate) fn terminate_pid_now(pid: u32, expected_exe_name: Option<&str>) {
    if is_pid_alive_owned(pid, expected_exe_name) {
        signal_pid_sync(pid, libc::SIGTERM);
    }
}

#[cfg(not(unix))]
pub(crate) fn terminate_pid_now(pid: u32, expected_exe_name: Option<&str>) {
    if pid == 0 {
        return;
    }
    let mut cmd = std::process::Command::new("taskkill");
    if let Some(filter) = safe_windows_imagename_filter(expected_exe_name) {
        cmd.args(["/FI", &filter]);
    }
    cmd.args(["/PID", &pid.to_string(), "/F"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = cmd.status();
}
