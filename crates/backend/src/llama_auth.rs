use std::fs::OpenOptions;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncSeekExt};
use yali_core::{BackendKind, CancellationToken, CoreError};

use crate::http_stream::{MAX_JSON_BODY_BYTES, read_bounded_bytes};
use crate::llama_child::{RunningInstance, abort_child, check_child_alive};
use crate::llama_lease::ensure_private_dir_sync;
use crate::llama_spec::LlamaServerConfig;

const MAX_STDERR_TAIL_BYTES: usize = 8 * 1024;
pub(crate) const HEALTH_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) fn open_stderr_log_file(
    runtime_dir: &Path,
    port: u16,
    nonce: &str,
) -> (Option<PathBuf>, Stdio) {
    if ensure_private_dir_sync(runtime_dir).is_err() {
        return (None, Stdio::null());
    }
    let path = runtime_dir.join(format!(
        "llama-stderr-{}-{port}-{nonce}.log",
        std::process::id()
    ));
    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    match opts.open(&path) {
        Ok(file) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
            }
            (Some(path), Stdio::from(file))
        }
        Err(_) => (None, Stdio::null()),
    }
}

pub(crate) async fn read_stderr_tail(path: &Path) -> String {
    let mut opts = tokio::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    opts.custom_flags(libc::O_NOFOLLOW);
    let Ok(mut file) = opts.open(path).await else {
        return String::new();
    };
    let Ok(meta) = file.metadata().await else {
        return String::new();
    };
    if !meta.is_file() {
        return String::new();
    }
    let tail_len = meta.len().min(MAX_STDERR_TAIL_BYTES as u64);
    let seek_offset = i64::try_from(tail_len).unwrap_or(MAX_STDERR_TAIL_BYTES as i64);
    if file.seek(SeekFrom::End(-seek_offset)).await.is_err() {
        return String::new();
    }
    let mut bytes = Vec::with_capacity(usize::try_from(tail_len).unwrap_or(MAX_STDERR_TAIL_BYTES));
    if file
        .take(MAX_STDERR_TAIL_BYTES as u64)
        .read_to_end(&mut bytes)
        .await
        .is_err()
    {
        return String::new();
    }
    String::from_utf8_lossy(&bytes).trim().to_owned()
}

fn derive_wrong_probe_key(api_key: &str) -> String {
    let prefix = if api_key.starts_with('0') { '1' } else { '0' };
    format!("{prefix}-invalid-probe-{:x}", api_key.len())
}

pub(crate) async fn verify_authenticated_server(
    http_client: &reqwest::Client,
    port: u16,
    api_key: &str,
) -> bool {
    let props_url = format!("http://127.0.0.1:{port}/props");
    // Probe with a guaranteed-wrong Bearer token BEFORE sending the real key so an unauthenticated
    // or accept-any-token port-squatter is rejected without ever receiving `LLAMA_API_KEY`.
    let wrong_key = derive_wrong_probe_key(api_key);
    let Ok(wrong_resp) = http_client
        .get(&props_url)
        .bearer_auth(&wrong_key)
        .timeout(HEALTH_PROBE_TIMEOUT)
        .send()
        .await
    else {
        return false;
    };
    if wrong_resp.status() != reqwest::StatusCode::UNAUTHORIZED {
        return false;
    }

    let Ok(auth_resp) = http_client
        .get(&props_url)
        .bearer_auth(api_key)
        .timeout(HEALTH_PROBE_TIMEOUT)
        .send()
        .await
    else {
        return false;
    };
    if !auth_resp.status().is_success() {
        return false;
    }
    let Ok(bytes) = read_bounded_bytes(
        BackendKind::LlamaServerLocal,
        auth_resp,
        MAX_JSON_BODY_BYTES,
    )
    .await
    else {
        return false;
    };
    let Ok(parsed) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    if !parsed.is_object() {
        return false;
    }

    let health_url = format!("http://127.0.0.1:{port}/health");
    http_client
        .get(&health_url)
        .bearer_auth(api_key)
        .timeout(HEALTH_PROBE_TIMEOUT)
        .send()
        .await
        .is_ok_and(|resp| resp.status().is_success())
}

pub(crate) async fn wait_until_healthy(
    http_client: &reqwest::Client,
    cfg: &LlamaServerConfig,
    instance: &mut RunningInstance,
    cancel: &CancellationToken,
    boot_cancel: &CancellationToken,
) -> Result<(), CoreError> {
    let deadline = Instant::now() + cfg.startup_timeout;
    loop {
        if cancel.is_cancelled() || boot_cancel.is_cancelled() {
            abort_child(instance, cfg.shutdown_timeout).await;
            return Err(CoreError::Cancelled);
        }
        check_child_alive(instance, cfg.shutdown_timeout).await?;

        let ready = tokio::select! {
            biased;
            () = cancel.cancelled() => {
                abort_child(instance, cfg.shutdown_timeout).await;
                return Err(CoreError::Cancelled);
            }
            () = boot_cancel.cancelled() => {
                abort_child(instance, cfg.shutdown_timeout).await;
                return Err(CoreError::Cancelled);
            }
            ok = verify_authenticated_server(http_client, instance.port, &instance.api_key) => ok,
        };
        if ready {
            check_child_alive(instance, cfg.shutdown_timeout).await?;
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(startup_timeout_error(cfg, instance).await);
        }
        tokio::select! {
            biased;
            () = cancel.cancelled() => {
                abort_child(instance, cfg.shutdown_timeout).await;
                return Err(CoreError::Cancelled);
            }
            () = boot_cancel.cancelled() => {
                abort_child(instance, cfg.shutdown_timeout).await;
                return Err(CoreError::Cancelled);
            }
            () = tokio::time::sleep(cfg.health_poll_interval) => {}
        }
    }
}

async fn startup_timeout_error(
    cfg: &LlamaServerConfig,
    instance: &mut RunningInstance,
) -> CoreError {
    let stderr = match &instance.stderr_path {
        Some(path) => read_stderr_tail(path).await,
        None => String::new(),
    };
    abort_child(instance, cfg.shutdown_timeout).await;
    if stderr.is_empty() {
        CoreError::Timeout(format!(
            "llama-server /health timed out after {:?}",
            cfg.startup_timeout
        ))
    } else {
        CoreError::Timeout(format!(
            "llama-server /health timed out after {:?}: {stderr}",
            cfg.startup_timeout
        ))
    }
}

/// Generates a CSPRNG user-facing Model Server bearer key (`sk-yali-<48 hex chars>`).
pub fn generate_server_api_key() -> Result<String, CoreError> {
    let mut bytes = [0_u8; 24];
    fill_os_random(&mut bytes).map_err(|err| CoreError::Backend {
        kind: BackendKind::LlamaServerLocal,
        message: format!("failed to generate Model Server API key: {err}"),
    })?;
    Ok(format!("sk-yali-{}", encode_lower_hex(&bytes)))
}

pub(crate) fn generate_internal_api_key() -> Result<String, CoreError> {
    let mut bytes = [0_u8; 32];
    fill_os_random(&mut bytes).map_err(|err| CoreError::Backend {
        kind: BackendKind::LlamaServerLocal,
        message: format!("failed to generate internal LLAMA_API_KEY: {err}"),
    })?;
    Ok(encode_lower_hex(&bytes))
}

pub(crate) fn generate_stderr_nonce() -> Result<String, CoreError> {
    let mut bytes = [0_u8; 8];
    fill_os_random(&mut bytes).map_err(|err| CoreError::Backend {
        kind: BackendKind::LlamaServerLocal,
        message: format!("failed to generate stderr log nonce: {err}"),
    })?;
    Ok(encode_lower_hex(&bytes))
}

fn encode_lower_hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

#[cfg(unix)]
fn fill_os_random(buf: &mut [u8]) -> std::io::Result<()> {
    use std::io::Read;
    let mut f = std::fs::File::open("/dev/urandom")?;
    f.read_exact(buf)
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn fill_os_random(buf: &mut [u8]) -> std::io::Result<()> {
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
    // SAFETY: `BCryptGenRandom` is a standard Windows CNG symbol exported by `bcrypt.dll`.
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(
            h_algorithm: *mut std::ffi::c_void,
            pb_buffer: *mut u8,
            cb_buffer: u32,
            dw_flags: u32,
        ) -> i32;
    }
    let len = u32::try_from(buf.len())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "buffer too large"))?;
    // SAFETY: `buf` is a valid mutable slice of `len` bytes and `BCRYPT_USE_SYSTEM_PREFERRED_RNG`
    // explicitly permits a null `h_algorithm` handle per Microsoft CNG documentation.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            len,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status >= 0 {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "BCryptGenRandom failed with NTSTATUS 0x{status:08x}"
        )))
    }
}
