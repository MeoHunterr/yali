use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;
use tokio::process::{Child, ChildStderr, Command};
use tokio::task::JoinHandle;
use yali_core::{BackendKind, CoreError};

use crate::llama_process::{LlamaLaunchSpec, LlamaServerConfig};
use crate::process_env::{apply_companion_library_env, resolve_llama_server_binary};

const MAX_STDERR_TAIL_BYTES: usize = 8 * 1024;

#[derive(Debug)]
pub(crate) struct RunningInstance {
    pub spec: LlamaLaunchSpec,
    pub port: u16,
    pub child: Child,
    pub stderr_tail: Arc<StdMutex<Vec<u8>>>,
    pub stderr_task: JoinHandle<()>,
}

impl Drop for RunningInstance {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        self.stderr_task.abort();
    }
}

pub(crate) async fn check_child_alive(
    instance: &mut RunningInstance,
    shutdown_timeout: Duration,
) -> Result<(), CoreError> {
    match instance.child.try_wait() {
        Ok(Some(status)) => {
            let _ =
                tokio::time::timeout(Duration::from_millis(100), &mut instance.stderr_task).await;
            let stderr = read_stderr_tail(&instance.stderr_tail);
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
    let mut cmd = Command::new(&resolved_bin);
    cmd.arg("--model").arg(&spec.model_path);
    if let Some(mmproj) = &spec.mmproj_path {
        cmd.arg("--mmproj").arg(mmproj);
    }
    cmd.arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(port.to_string())
        .arg("--ctx-size")
        .arg(spec.ctx_size.to_string())
        .arg("--n-gpu-layers")
        .arg(spec.n_gpu_layers.to_string())
        .args(&config.extra_args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    apply_companion_library_env(&mut cmd, &resolved_bin);

    let mut child = cmd.spawn().map_err(|err| CoreError::Backend {
        kind: BackendKind::LlamaServerLocal,
        message: format!("failed to spawn {}: {err}", resolved_bin.display()),
    })?;

    let stderr_tail = Arc::new(StdMutex::new(Vec::new()));
    let stderr_task = spawn_stderr_drain(child.stderr.take(), Arc::clone(&stderr_tail));

    Ok(RunningInstance {
        spec,
        port,
        child,
        stderr_tail,
        stderr_task,
    })
}

fn spawn_stderr_drain(stderr: Option<ChildStderr>, tail: Arc<StdMutex<Vec<u8>>>) -> JoinHandle<()> {
    // Continuously drain stderr so pipe buffer saturation (>64 KiB) never blocks `llama-server`.
    tokio::spawn(async move {
        let Some(mut reader) = stderr else {
            return;
        };
        let mut chunk = [0_u8; 1024];
        loop {
            match reader.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(read_len) => {
                    let mut guard = match tail.lock() {
                        Ok(g) => g,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    guard.extend_from_slice(&chunk[..read_len]);
                    if guard.len() > MAX_STDERR_TAIL_BYTES {
                        let excess = guard.len() - MAX_STDERR_TAIL_BYTES;
                        guard.drain(..excess);
                    }
                }
            }
        }
    })
}

pub(crate) fn read_stderr_tail(tail: &Arc<StdMutex<Vec<u8>>>) -> String {
    let guard = match tail.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    String::from_utf8_lossy(&guard).trim().to_owned()
}

pub(crate) async fn abort_child(instance: &mut RunningInstance, timeout: Duration) {
    let _ = instance.child.start_kill();
    let _ = tokio::time::timeout(timeout, instance.child.wait()).await;
    instance.stderr_task.abort();
}
