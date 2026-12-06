use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::process::{Child, Command};
use yali_core::{BackendKind, CoreError};

use crate::llama_process::{LlamaLaunchSpec, LlamaServerConfig};
use crate::process_env::{apply_companion_library_env, resolve_llama_server_binary};

const MAX_STDERR_TAIL_BYTES: usize = 8 * 1024;

#[derive(Debug)]
pub(crate) struct RunningInstance {
    pub spec: LlamaLaunchSpec,
    pub port: u16,
    pub child: Child,
    pub stderr_path: PathBuf,
    pub eject_on_exit: Arc<AtomicBool>,
}

impl Drop for RunningInstance {
    fn drop(&mut self) {
        if self.eject_on_exit.load(Ordering::Acquire) {
            let _ = self.child.start_kill();
            let _ = std::fs::remove_file(&self.stderr_path);
        }
    }
}

pub(crate) async fn check_child_alive(
    instance: &mut RunningInstance,
    shutdown_timeout: Duration,
) -> Result<(), CoreError> {
    match instance.child.try_wait() {
        Ok(Some(status)) => {
            let stderr = read_stderr_tail(&instance.stderr_path).await;
            let _ = tokio::fs::remove_file(&instance.stderr_path).await;
            let detail = if stderr.is_empty() {
                format!("llama-server exited early with {status}")
            } else {
                format!("llama-server exited early with {status}: {stderr}")
            };
            Err(CoreError::Backend {
                kind: BackendKind::LlamaServerLocal,
                message: detail,
            })
        }
        Err(err) => {
            abort_child(instance, shutdown_timeout).await;
            Err(CoreError::Backend {
                kind: BackendKind::LlamaServerLocal,
                message: format!("failed polling llama-server process state: {err}"),
            })
        }
        Ok(None) => Ok(()),
    }
}

pub(crate) async fn verify_gguf_exists(path: &Path) -> Result<(), CoreError> {
    let meta = tokio::fs::metadata(path)
        .await
        .map_err(|_| CoreError::NotFound {
            entity: "gguf_model".to_owned(),
            id: path.display().to_string(),
        })?;
    if !meta.is_file() {
        return Err(CoreError::Validation(format!(
            "gguf path is not a regular file: {}",
            path.display()
        )));
    }
    Ok(())
}

pub(crate) async fn allocate_localhost_port() -> Result<u16, CoreError> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|err| CoreError::Backend {
            kind: BackendKind::LlamaServerLocal,
            message: format!("failed to bind ephemeral localhost port: {err}"),
        })?;
    let addr = listener.local_addr().map_err(|err| CoreError::Backend {
        kind: BackendKind::LlamaServerLocal,
        message: format!("failed to read ephemeral localhost port: {err}"),
    })?;
    Ok(addr.port())
}

pub(crate) fn spawn_llama_child(
    config: &LlamaServerConfig,
    spec: LlamaLaunchSpec,
    port: u16,
    eject_on_exit: Arc<AtomicBool>,
) -> Result<RunningInstance, CoreError> {
    let resolved_bin = resolve_llama_server_binary(&config.binary_path).ok_or_else(|| {
        CoreError::Backend {
            kind: BackendKind::LlamaServerLocal,
            message: format!(
                "llama-server binary not found ({}); install it in Settings or select a binary path",
                config.binary_path.display()
            ),
        }
    })?;
    // Redirect stderr to a temp file instead of a pipe so keeping `llama-server` warm after UI exit
    // (`eject_on_exit == false`) can never hit SIGPIPE/EPIPE when the parent process terminates.
    let (stderr_path, stderr_stdio) = open_stderr_log_file(port);

    let mut cmd = Command::new(&resolved_bin);
    cmd.arg("--model").arg(&spec.model_path);
    if let Some(mmproj) = &spec.mmproj_path {
        cmd.arg("--mmproj").arg(mmproj);
    }
    cmd.args(["--host", "127.0.0.1", "--port"])
        .arg(port.to_string())
        .arg("--ctx-size")
        .arg(spec.ctx_size.to_string())
        .arg("--n-gpu-layers")
        .arg(spec.n_gpu_layers.to_string())
        .args(&config.extra_args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr_stdio)
        .kill_on_drop(false);
    #[cfg(unix)]
    cmd.process_group(0);
    apply_companion_library_env(&mut cmd, &resolved_bin);

    let child = cmd.spawn().map_err(|err| CoreError::Backend {
        kind: BackendKind::LlamaServerLocal,
        message: format!("failed to spawn {}: {err}", resolved_bin.display()),
    })?;

    Ok(RunningInstance {
        spec,
        port,
        child,
        stderr_path,
        eject_on_exit,
    })
}

fn open_stderr_log_file(port: u16) -> (PathBuf, Stdio) {
    let path = std::env::temp_dir().join(format!(
        "yali-llama-stderr-{}-{port}.log",
        std::process::id()
    ));
    let stdio = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&path)
        .map_or_else(|_| Stdio::null(), Stdio::from);
    (path, stdio)
}

pub(crate) async fn read_stderr_tail(path: &Path) -> String {
    let Ok(bytes) = tokio::fs::read(path).await else {
        return String::new();
    };
    let start = bytes.len().saturating_sub(MAX_STDERR_TAIL_BYTES);
    String::from_utf8_lossy(&bytes[start..]).trim().to_owned()
}

pub(crate) async fn abort_child(instance: &mut RunningInstance, timeout: Duration) {
    let _ = instance.child.start_kill();
    let _ = tokio::time::timeout(timeout, instance.child.wait()).await;
    let _ = tokio::fs::remove_file(&instance.stderr_path).await;
}
