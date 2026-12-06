use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

#[cfg(target_os = "linux")]
pub(crate) fn is_pid_alive_owned(pid: u32) -> bool {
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
    !after_comm.1.trim_start().starts_with('Z')
}

#[cfg(all(unix, not(target_os = "linux")))]
pub(crate) fn is_pid_alive_owned(pid: u32) -> bool {
    let Ok(raw_pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    if raw_pid <= 0 {
        return false;
    }
    // SAFETY: `kill(pid, 0)` performs an existence/permission check without delivering a signal.
    #[allow(unsafe_code)]
    unsafe {
        libc::kill(raw_pid, 0) == 0
    }
}

#[cfg(not(unix))]
pub(crate) fn is_pid_alive_owned(pid: u32) -> bool {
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
pub(crate) async fn terminate_pid(pid: u32, timeout: Duration) {
    if !is_pid_alive_owned(pid) {
        return;
    }
    signal_pid_sync(pid, libc::SIGTERM);
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if !is_pid_alive_owned(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    if is_pid_alive_owned(pid) {
        signal_pid_sync(pid, libc::SIGKILL);
    }
    let kill_deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < kill_deadline && is_pid_alive_owned(pid) {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[cfg(not(unix))]
pub(crate) async fn terminate_pid(pid: u32, timeout: Duration) {
    let _ = timeout;
    if pid == 0 {
        return;
    }
    let _ = tokio::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await;
}

#[cfg(unix)]
pub(crate) fn terminate_pid_now(pid: u32) {
    if is_pid_alive_owned(pid) {
        signal_pid_sync(pid, libc::SIGTERM);
    }
}

#[cfg(not(unix))]
pub(crate) fn terminate_pid_now(pid: u32) {
    if pid == 0 {
        return;
    }
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}
