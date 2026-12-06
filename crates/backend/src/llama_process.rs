use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::Mutex as AsyncMutex;
use yali_core::{BackendKind, CancellationToken, CoreError, OffloadPlan};

use crate::llama_child::{
    RunningInstance, abort_child, allocate_localhost_port, check_child_alive, read_stderr_tail,
    spawn_llama_child, verify_gguf_exists,
};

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
    pub mmproj_path: Option<PathBuf>,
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
        if !has_gguf_extension(&model_path) {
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
            mmproj_path: None,
            ctx_size,
            n_gpu_layers,
        })
    }

    pub fn with_mmproj(
        mut self,
        mmproj_path: Option<impl Into<PathBuf>>,
    ) -> Result<Self, CoreError> {
        let Some(raw) = mmproj_path else {
            self.mmproj_path = None;
            return Ok(self);
        };
        let path = raw.into();
        if !has_gguf_extension(&path) {
            return Err(CoreError::Validation(format!(
                "mmproj path must point to a .gguf file: {}",
                path.display()
            )));
        }
        self.mmproj_path = Some(path);
        Ok(self)
    }

    pub fn with_mmproj_if_enabled(
        mut self,
        mmproj_path: Option<impl Into<PathBuf>>,
        vision_enabled: bool,
    ) -> Result<Self, CoreError> {
        if !vision_enabled {
            self.mmproj_path = None;
            return Ok(self);
        }
        self.with_mmproj(mmproj_path)
    }
}

fn has_gguf_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"))
}

#[derive(Debug)]
pub struct LlamaServerManager {
    config: LlamaServerConfig,
    http_client: reqwest::Client,
    active: AsyncMutex<Option<RunningInstance>>,
    eject_on_exit: Arc<AtomicBool>,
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
            eject_on_exit: Arc::new(AtomicBool::new(true)),
        })
    }

    pub fn with_client(config: LlamaServerConfig, http_client: reqwest::Client) -> Self {
        Self {
            config,
            http_client,
            active: AsyncMutex::new(None),
            eject_on_exit: Arc::new(AtomicBool::new(true)),
        }
    }

    pub fn set_eject_on_exit(&self, enabled: bool) {
        self.eject_on_exit.store(enabled, Ordering::Release);
    }

    pub fn eject_on_exit(&self) -> bool {
        self.eject_on_exit.load(Ordering::Acquire)
    }

    pub async fn active_pid(&self) -> Option<u32> {
        let mut guard = self.active.lock().await;
        let running = guard.as_mut()?;
        match running.child.try_wait() {
            Ok(None) => running.child.id(),
            _ => None,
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
        if let Ok(mut guard) = self.active.try_lock()
            && let Some(mut instance) = guard.take()
        {
            let _ = instance.child.start_kill();
            let _ = std::fs::remove_file(&instance.stderr_path);
        }
    }

    pub fn kill_active_on_exit(&self) {
        if self.eject_on_exit() {
            self.kill_active_now();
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
        if let Some(mmproj) = &spec.mmproj_path {
            verify_gguf_exists(mmproj).await?;
        }
        let port = allocate_localhost_port().await?;
        let mut instance =
            spawn_llama_child(&self.config, spec, port, Arc::clone(&self.eject_on_exit))?;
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
                let stderr = read_stderr_tail(&instance.stderr_path).await;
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
