use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;
use tokio::process::{Child, ChildStderr, Command};
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinHandle;
use yali_core::{BackendKind, CancellationToken, CoreError, OffloadPlan};

use crate::process_env::apply_companion_library_env;

const MAX_STDERR_TAIL_BYTES: usize = 8 * 1024;
const HEALTH_PROBE_TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Debug, Clone)]
pub struct LlamaServerConfig {
    pub binary_path: PathBuf,
    pub startup_timeout: Duration,
    pub health_poll_interval: Duration,
    pub shutdown_timeout: Duration,
    pub extra_args: Vec<String>,
}

impl Default for LlamaServerConfig {
    fn default() -> Self {
        Self {
            binary_path: PathBuf::from("llama-server"),
            startup_timeout: Duration::from_secs(60),
            health_poll_interval: Duration::from_millis(100),
            shutdown_timeout: Duration::from_secs(5),
            extra_args: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlamaLaunchSpec {
    pub model_path: PathBuf,
    pub ctx_size: u32,
    pub n_gpu_layers: u32,
}

impl LlamaLaunchSpec {
    pub fn new(
        model_path: impl Into<PathBuf>,
        ctx_size: u32,
        offload_plan: Option<OffloadPlan>,
    ) -> Result<Self, CoreError> {
        if ctx_size == 0 {
            return Err(CoreError::Validation(
                "ctx_size must be greater than zero".to_owned(),
            ));
        }
        let model_path = model_path.into();
        let has_gguf_ext = model_path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"));
        if !has_gguf_ext {
            return Err(CoreError::Validation(format!(
                "local model path must point to a .gguf file: {}",
                model_path.display()
            )));
        }
        let n_gpu_layers = match offload_plan {
            Some(plan) => {
                plan.validate()?;
                plan.n_gpu_layers
            }
            None => 0,
        };
        Ok(Self {
            model_path,
            ctx_size,
            n_gpu_layers,
        })
    }
}

#[derive(Debug)]
struct RunningInstance {
    spec: LlamaLaunchSpec,
    port: u16,
    child: Child,
    stderr_tail: Arc<StdMutex<Vec<u8>>>,
    stderr_task: JoinHandle<()>,
}

impl Drop for RunningInstance {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        self.stderr_task.abort();
    }
}

#[derive(Debug)]
pub struct LlamaServerManager {
    config: LlamaServerConfig,
    http_client: reqwest::Client,
    active: AsyncMutex<Option<RunningInstance>>,
}

impl LlamaServerManager {
    pub fn new(config: LlamaServerConfig) -> Result<Self, CoreError> {
        let http_client = reqwest::Client::builder()
            .connect_timeout(HEALTH_PROBE_TIMEOUT)
            .build()
            .map_err(|err| CoreError::Backend {
                kind: BackendKind::LlamaServerLocal,
                message: format!("failed to create health probe client: {err}"),
            })?;
        Ok(Self {
            config,
            http_client,
            active: AsyncMutex::new(None),
        })
    }

    pub fn with_client(config: LlamaServerConfig, http_client: reqwest::Client) -> Self {
        Self {
            config,
            http_client,
            active: AsyncMutex::new(None),
        }
    }

    pub fn binary_path(&self) -> &PathBuf {
        &self.config.binary_path
    }

    pub async fn active_endpoint(&self) -> Option<(LlamaLaunchSpec, String)> {
        let mut guard = self.active.lock().await;
        let running = guard.as_mut()?;
        match running.child.try_wait() {
            Ok(None) => Some((
                running.spec.clone(),
                format!("http://127.0.0.1:{}", running.port),
            )),
            _ => {
                if let Some(mut stale) = guard.take() {
                    abort_child(&mut stale, self.config.shutdown_timeout).await;
                }
                None
            }
        }
    }

    pub async fn shutdown(&self) -> Result<(), CoreError> {
        let mut guard = self.active.lock().await;
        if let Some(mut instance) = guard.take() {
            abort_child(&mut instance, self.config.shutdown_timeout).await;
        }
        Ok(())
    }

    pub fn kill_active_now(&self) {
        if let Ok(mut guard) = self.active.try_lock() {
            let _ = guard.take();
        }
    }

    pub async fn ensure_running(
        &self,
        spec: LlamaLaunchSpec,
        cancel: &CancellationToken,
    ) -> Result<String, CoreError> {
        // Hold the async mutex across teardown, spawn, and `/health` readiness so concurrent callers
        // can never overlap two local `llama-server` processes in GPU VRAM.
        let mut guard = self.active.lock().await;

        if let Some(running) = guard.as_mut() {
            let alive = matches!(running.child.try_wait(), Ok(None));
            if alive && running.spec == spec && self.probe_health_once(running.port).await {
                return Ok(format!("http://127.0.0.1:{}", running.port));
            }
            if let Some(mut old) = guard.take() {
                abort_child(&mut old, self.config.shutdown_timeout).await;
            }
        }

        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        verify_gguf_exists(&spec.model_path).await?;
        let port = allocate_localhost_port().await?;
        let mut instance = spawn_llama_child(&self.config, spec, port)?;
        self.wait_until_healthy(&mut instance, cancel).await?;
        let base_url = format!("http://127.0.0.1:{}", instance.port);
        *guard = Some(instance);
        Ok(base_url)
    }

    async fn wait_until_healthy(
        &self,
        instance: &mut RunningInstance,
        cancel: &CancellationToken,
    ) -> Result<(), CoreError> {
        let deadline = Instant::now() + self.config.startup_timeout;

        loop {
            if cancel.is_cancelled() {
                abort_child(instance, self.config.shutdown_timeout).await;
                return Err(CoreError::Cancelled);
            }

            check_child_alive(instance, self.config.shutdown_timeout).await?;

            if self.probe_health_once(instance.port).await {
                return Ok(());
            }

            if Instant::now() >= deadline {
                let stderr = read_stderr_tail(&instance.stderr_tail);
                abort_child(instance, self.config.shutdown_timeout).await;
                let msg = if stderr.is_empty() {
                    format!(
                        "llama-server /health timed out after {:?}",
                        self.config.startup_timeout
                    )
                } else {
                    format!(
                        "llama-server /health timed out after {:?}: {stderr}",
                        self.config.startup_timeout
                    )
                };
                return Err(CoreError::Timeout(msg));
            }

            tokio::select! {
                biased;
                () = cancel.cancelled() => {
                    abort_child(instance, self.config.shutdown_timeout).await;
                    return Err(CoreError::Cancelled);
                }
                () = tokio::time::sleep(self.config.health_poll_interval) => {}
            }
        }
    }

    async fn probe_health_once(&self, port: u16) -> bool {
        let url = format!("http://127.0.0.1:{port}/health");
        let Ok(resp) = self
            .http_client
            .get(url)
            .timeout(HEALTH_PROBE_TIMEOUT)
            .send()
            .await
        else {
            return false;
        };
        resp.status().is_success()
    }
}

async fn check_child_alive(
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

async fn verify_gguf_exists(path: &PathBuf) -> Result<(), CoreError> {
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

async fn allocate_localhost_port() -> Result<u16, CoreError> {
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

fn spawn_llama_child(
    config: &LlamaServerConfig,
    spec: LlamaLaunchSpec,
    port: u16,
) -> Result<RunningInstance, CoreError> {
    let mut cmd = Command::new(&config.binary_path);
    cmd.arg("--model")
        .arg(&spec.model_path)
        .arg("--host")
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
    apply_companion_library_env(&mut cmd, &config.binary_path);

    let mut child = cmd.spawn().map_err(|err| CoreError::Backend {
        kind: BackendKind::LlamaServerLocal,
        message: format!("failed to spawn {}: {err}", config.binary_path.display()),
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

fn read_stderr_tail(tail: &Arc<StdMutex<Vec<u8>>>) -> String {
    let guard = match tail.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    String::from_utf8_lossy(&guard).trim().to_owned()
}

async fn abort_child(instance: &mut RunningInstance, timeout: Duration) {
    let _ = instance.child.start_kill();
    let _ = tokio::time::timeout(timeout, instance.child.wait()).await;
    instance.stderr_task.abort();
}
