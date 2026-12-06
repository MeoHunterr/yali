use std::fmt;
use std::fs::OpenOptions;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::llama_auth::verify_authenticated_server;
use crate::llama_child::{ManagedProcess, RunningInstance};
use crate::llama_spec::LlamaLaunchSpec;

const WARM_ENGINE_FILENAME: &str = "warm-engine.json";
const MAX_WARM_LEASE_BYTES: u64 = 64 * 1024;
static LEASE_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct WarmEngineLease {
    pub pid: u32,
    pub port: u16,
    pub spec: LlamaLaunchSpec,
    pub llama_api_key: String,
    #[serde(default)]
    pub stderr_path: Option<PathBuf>,
}

impl fmt::Debug for WarmEngineLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WarmEngineLease")
            .field("pid", &self.pid)
            .field("port", &self.port)
            .field("spec", &self.spec)
            .field("llama_api_key", &"<redacted>")
            .field("stderr_path", &self.stderr_path)
            .finish()
    }
}

pub(crate) fn default_manager_runtime_dir() -> PathBuf {
    #[cfg(not(test))]
    {
        resolve_runtime_dir()
    }
    #[cfg(test)]
    {
        static TEST_RT_SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = TEST_RT_SEQ.fetch_add(1, Ordering::Relaxed);
        let _ = resolve_runtime_dir;
        std::env::temp_dir().join(format!("yali-test-rt-{}-{seq}", std::process::id()))
    }
}

pub(crate) fn resolve_runtime_dir() -> PathBuf {
    if let Ok(override_dir) = std::env::var("YALI_RUNTIME_DIR")
        && !override_dir.trim().is_empty()
    {
        return PathBuf::from(override_dir);
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        return Path::new(&xdg).join("yali").join("runtime");
    }
    if cfg!(target_os = "windows")
        && let Ok(appdata) = std::env::var("LOCALAPPDATA")
        && !appdata.trim().is_empty()
    {
        return Path::new(&appdata).join("yali").join("runtime");
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        if cfg!(target_os = "macos") {
            return Path::new(&home).join("Library/Application Support/yali/runtime");
        }
        return Path::new(&home).join(".local/share/yali/runtime");
    }
    std::env::temp_dir().join(format!("yali-runtime-{}", std::process::id()))
}

pub(crate) fn warm_lease_path(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join(WARM_ENGINE_FILENAME)
}

pub(crate) fn ensure_private_dir_sync(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        set_dir_mode_0700_nofollow(dir)?;
        if let Some(parent) = dir.parent()
            && parent.file_name().and_then(|n| n.to_str()) == Some("yali")
        {
            let _ = set_dir_mode_0700_nofollow(parent);
        }
    }
    Ok(())
}

#[cfg(unix)]
fn set_dir_mode_0700_nofollow(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let meta = std::fs::symlink_metadata(dir)?;
    if meta.file_type().is_symlink() {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("refusing to use symlink runtime dir {}", dir.display()),
        ));
    }
    let handle = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)?;
    handle.set_permissions(std::fs::Permissions::from_mode(0o700))
}

pub(crate) async fn write_warm_lease(
    runtime_dir: PathBuf,
    lease: WarmEngineLease,
) -> io::Result<()> {
    tokio::task::spawn_blocking(move || write_warm_lease_sync(&runtime_dir, &lease))
        .await
        .map_err(|err| io::Error::other(err.to_string()))?
}

fn write_warm_lease_sync(runtime_dir: &Path, lease: &WarmEngineLease) -> io::Result<()> {
    ensure_private_dir_sync(runtime_dir)?;
    let target = warm_lease_path(runtime_dir);
    if let Ok(meta) = std::fs::symlink_metadata(&target)
        && meta.file_type().is_symlink()
    {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "refusing to overwrite symlink warm-engine lease file",
        ));
    }
    let payload = serde_json::to_vec_pretty(lease)
        .map_err(|err| io::Error::new(ErrorKind::InvalidData, err.to_string()))?;
    let seq = LEASE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = runtime_dir.join(format!(".warm-engine-{}-{seq}.tmp", std::process::id()));
    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts.open(&tmp)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(&payload)?;
    file.sync_all()?;
    drop(file);
    #[cfg(windows)]
    let _ = std::fs::remove_file(&target);
    if let Err(err) = std::fs::rename(&tmp, &target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

pub(crate) async fn read_warm_lease(runtime_dir: PathBuf) -> Option<WarmEngineLease> {
    tokio::task::spawn_blocking(move || read_warm_lease_sync(&runtime_dir))
        .await
        .ok()
        .flatten()
}

fn read_warm_lease_sync(runtime_dir: &Path) -> Option<WarmEngineLease> {
    let path = warm_lease_path(runtime_dir);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = opts.open(&path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_WARM_LEASE_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_WARM_LEASE_BYTES {
        return None;
    }
    let lease: WarmEngineLease = serde_json::from_slice(&buf).ok()?;
    if lease.pid == 0 || lease.port == 0 || lease.llama_api_key.trim().is_empty() {
        return None;
    }
    Some(lease)
}

pub(crate) async fn remove_warm_lease(runtime_dir: &Path) {
    let path = warm_lease_path(runtime_dir);
    let _ = tokio::fs::remove_file(path).await;
}

pub(crate) async fn remove_stale_stderr(runtime_dir: &Path, stderr_path: Option<&Path>) {
    if let Some(path) = stderr_path
        && path.parent() == Some(runtime_dir)
    {
        let _ = tokio::fs::remove_file(path).await;
    }
}

pub(crate) async fn probe_and_adopt_warm_lease(
    http_client: &reqwest::Client,
    runtime_dir: &Path,
    eject_on_exit: &Arc<AtomicBool>,
) -> Option<RunningInstance> {
    let lease = read_warm_lease(runtime_dir.to_path_buf()).await?;
    if is_pid_alive_owned(lease.pid)
        && verify_authenticated_server(http_client, lease.port, &lease.llama_api_key).await
    {
        return Some(RunningInstance {
            spec: lease.spec,
            port: lease.port,
            api_key: lease.llama_api_key,
            process: ManagedProcess::Adopted { pid: lease.pid },
            stderr_path: lease.stderr_path,
            runtime_dir: runtime_dir.to_path_buf(),
            eject_on_exit: Arc::clone(eject_on_exit),
            promoted: true,
        });
    }
    remove_stale_stderr(runtime_dir, lease.stderr_path.as_deref()).await;
    remove_warm_lease(runtime_dir).await;
    None
}

pub(crate) fn remove_warm_lease_sync(runtime_dir: &Path) {
    let _ = std::fs::remove_file(warm_lease_path(runtime_dir));
}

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
    signal_pid_sync(pid, libc::SIGKILL);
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
