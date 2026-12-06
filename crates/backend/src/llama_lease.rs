use std::fmt;
use std::fs::OpenOptions;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::llama_auth::verify_authenticated_server;
use crate::llama_child::{ManagedProcess, RunningInstance};
use crate::llama_pid::{is_pid_alive_owned, read_pid_exe_name};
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
    #[serde(default)]
    pub expected_exe_name: Option<String>,
}

impl fmt::Debug for WarmEngineLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WarmEngineLease")
            .field("pid", &self.pid)
            .field("port", &self.port)
            .field("spec", &self.spec)
            .field("llama_api_key", &"<redacted>")
            .field("stderr_path", &self.stderr_path)
            .field("expected_exe_name", &self.expected_exe_name)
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
    resolve_runtime_dir_with(
        cfg!(target_os = "windows"),
        cfg!(target_os = "macos"),
        |k| std::env::var(k).ok(),
    )
}

pub(crate) fn resolve_runtime_dir_with(
    is_windows: bool,
    is_macos: bool,
    get_env: impl Fn(&str) -> Option<String>,
) -> PathBuf {
    let env = |k: &str| get_env(k).filter(|v| !v.trim().is_empty());
    if let Some(override_dir) = env("YALI_RUNTIME_DIR") {
        return PathBuf::from(override_dir);
    }
    if let Some(xdg) = env("XDG_DATA_HOME") {
        return Path::new(&xdg).join("yali").join("runtime");
    }
    if is_windows {
        if let Some(appdata) = env("LOCALAPPDATA") {
            return Path::new(&appdata).join("yali").join("runtime");
        }
        if let Some(profile) = env("USERPROFILE") {
            return Path::new(&profile)
                .join("AppData")
                .join("Local")
                .join("yali")
                .join("runtime");
        }
    }
    if let Some(home) = env("HOME") {
        return if is_macos {
            Path::new(&home)
                .join("Library")
                .join("Application Support")
                .join("yali")
                .join("runtime")
        } else {
            Path::new(&home)
                .join(".local")
                .join("share")
                .join("yali")
                .join("runtime")
        };
    }
    std::env::temp_dir().join(format!("yali-runtime-{}", std::process::id()))
}

pub(crate) fn warm_lease_path(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join(WARM_ENGINE_FILENAME)
}

pub(crate) fn ensure_private_dir_sync(dir: &Path) -> io::Result<()> {
    reject_symlink_dir_sync(dir)?;
    if let Some(parent) = dir.parent()
        && parent.file_name().and_then(|n| n.to_str()) == Some("yali")
    {
        reject_symlink_dir_sync(parent)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        set_dir_mode_0700_nofollow(dir)?;
        if let Some(parent) = dir.parent()
            && parent.file_name().and_then(|n| n.to_str()) == Some("yali")
        {
            set_dir_mode_0700_nofollow(parent)?;
        }
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)?;
    Ok(())
}

fn reject_symlink_dir_sync(dir: &Path) -> io::Result<()> {
    if let Ok(meta) = std::fs::symlink_metadata(dir)
        && meta.file_type().is_symlink()
    {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("refusing to use symlink runtime dir {}", dir.display()),
        ));
    }
    Ok(())
}

fn is_real_dir_sync(dir: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    if let Some(parent) = dir.parent()
        && parent.file_name().and_then(|n| n.to_str()) == Some("yali")
        && std::fs::symlink_metadata(parent).is_ok_and(|m| m.file_type().is_symlink())
    {
        return false;
    }
    true
}

async fn is_real_dir_async(dir: &Path) -> bool {
    let Ok(meta) = tokio::fs::symlink_metadata(dir).await else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    if let Some(parent) = dir.parent()
        && parent.file_name().and_then(|n| n.to_str()) == Some("yali")
        && tokio::fs::symlink_metadata(parent)
            .await
            .is_ok_and(|m| m.file_type().is_symlink())
    {
        return false;
    }
    true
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
    if !is_real_dir_sync(runtime_dir) {
        return None;
    }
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
    let mut lease: WarmEngineLease = serde_json::from_slice(&buf).ok()?;
    if lease.pid == 0 || lease.port == 0 || lease.llama_api_key.trim().is_empty() {
        return None;
    }
    lease.stderr_path = lease
        .stderr_path
        .as_deref()
        .and_then(|p| validated_stderr_path(runtime_dir, p));
    Some(lease)
}

pub(crate) async fn remove_warm_lease(runtime_dir: &Path) {
    if !is_real_dir_async(runtime_dir).await {
        return;
    }
    let path = warm_lease_path(runtime_dir);
    if tokio::fs::symlink_metadata(&path)
        .await
        .is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
    {
        let _ = tokio::fs::remove_file(path).await;
    }
}

pub(crate) fn validated_stderr_path(runtime_dir: &Path, path: &Path) -> Option<PathBuf> {
    if path.parent() != Some(runtime_dir) {
        return None;
    }
    let name = path.file_name().and_then(|n| n.to_str())?;
    let rest = name
        .strip_prefix("llama-stderr-")
        .and_then(|s| s.strip_suffix(".log"))?;
    if rest.is_empty()
        || !rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    Some(runtime_dir.join(name))
}

pub(crate) async fn remove_stale_stderr(runtime_dir: &Path, stderr_path: Option<&Path>) {
    if !is_real_dir_async(runtime_dir).await {
        return;
    }
    if let Some(candidate) = stderr_path.and_then(|p| validated_stderr_path(runtime_dir, p))
        && tokio::fs::symlink_metadata(&candidate)
            .await
            .is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
    {
        let _ = tokio::fs::remove_file(candidate).await;
    }
}

pub(crate) fn remove_stale_stderr_sync(runtime_dir: &Path, stderr_path: Option<&Path>) {
    if !is_real_dir_sync(runtime_dir) {
        return;
    }
    if let Some(candidate) = stderr_path.and_then(|p| validated_stderr_path(runtime_dir, p))
        && std::fs::symlink_metadata(&candidate)
            .is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
    {
        let _ = std::fs::remove_file(candidate);
    }
}

pub(crate) async fn probe_and_adopt_warm_lease(
    http_client: &reqwest::Client,
    runtime_dir: &Path,
    eject_on_exit: &Arc<AtomicBool>,
) -> Option<RunningInstance> {
    let lease = read_warm_lease(runtime_dir.to_path_buf()).await?;
    if is_pid_alive_owned(lease.pid, lease.expected_exe_name.as_deref())
        && verify_authenticated_server(http_client, lease.port, &lease.llama_api_key).await
    {
        let expected_exe_name = lease
            .expected_exe_name
            .or_else(|| read_pid_exe_name(lease.pid));
        return Some(RunningInstance {
            spec: lease.spec,
            port: lease.port,
            api_key: lease.llama_api_key,
            process: ManagedProcess::Adopted {
                pid: lease.pid,
                expected_exe_name,
            },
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
    if !is_real_dir_sync(runtime_dir) {
        return;
    }
    let path = warm_lease_path(runtime_dir);
    if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_symlink() && m.is_file()) {
        let _ = std::fs::remove_file(path);
    }
}
