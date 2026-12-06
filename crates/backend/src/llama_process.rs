use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex as StdMutex, RwLock as StdRwLock};
use std::time::Duration;

use tokio::sync::{Mutex as AsyncMutex, RwLock as AsyncRwLock};
use yali_core::{BackendKind, CancellationToken, CoreError};

use crate::llama_auth::{HEALTH_PROBE_TIMEOUT, verify_authenticated_server, wait_until_healthy};
use crate::llama_child::{
    ManagedProcess, RunningInstance, abort_child, allocate_localhost_port, spawn_llama_child,
    verify_gguf_exists,
};
use crate::llama_lease::{
    WarmEngineLease, default_manager_runtime_dir, is_pid_alive_owned, read_warm_lease,
    remove_warm_lease, remove_warm_lease_sync, terminate_pid, terminate_pid_now, write_warm_lease,
};
pub use crate::llama_spec::{LlamaLaunchSpec, LlamaServerConfig, UpstreamLease};

const DEFAULT_LEASE_WAIT_TIMEOUT: Duration = Duration::from_secs(120);
pub(crate) const BUSY_LEASE_ERR_PREFIX: &str = "model server busy:";

pub struct LlamaServerManager {
    config: StdRwLock<LlamaServerConfig>,
    runtime_dir: PathBuf,
    http_client: reqwest::Client,
    boot_gate: AsyncMutex<()>,
    state: Arc<AsyncRwLock<Option<RunningInstance>>>,
    active_boot_cancel: StdMutex<Option<CancellationToken>>,
    eject_on_exit: Arc<AtomicBool>,
    active_pid_atomic: AtomicU32,
    lease_wait_timeout: Duration,
}

impl fmt::Debug for LlamaServerManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LlamaServerManager")
            .field("runtime_dir", &self.runtime_dir)
            .field("eject_on_exit", &self.eject_on_exit())
            .finish()
    }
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
        Ok(Self::with_client(config, http_client))
    }

    pub fn with_client(config: LlamaServerConfig, http_client: reqwest::Client) -> Self {
        Self {
            config: StdRwLock::new(config),
            runtime_dir: default_manager_runtime_dir(),
            http_client,
            boot_gate: AsyncMutex::new(()),
            state: Arc::new(AsyncRwLock::new(None)),
            active_boot_cancel: StdMutex::new(None),
            eject_on_exit: Arc::new(AtomicBool::new(true)),
            active_pid_atomic: AtomicU32::new(0),
            lease_wait_timeout: DEFAULT_LEASE_WAIT_TIMEOUT,
        }
    }

    pub fn with_runtime_dir(mut self, runtime_dir: PathBuf) -> Self {
        self.runtime_dir = runtime_dir;
        self
    }

    pub fn with_lease_wait_timeout(mut self, timeout: Duration) -> Self {
        self.lease_wait_timeout = timeout;
        self
    }

    pub fn set_eject_on_exit(&self, enabled: bool) {
        self.eject_on_exit.store(enabled, Ordering::Release);
    }

    pub fn eject_on_exit(&self) -> bool {
        self.eject_on_exit.load(Ordering::Acquire)
    }

    pub fn binary_path(&self) -> PathBuf {
        self.config_snapshot().binary_path
    }

    pub async fn set_binary_path(&self, new_path: PathBuf) -> Result<(), CoreError> {
        let changed = {
            let mut cfg = match self.config.write() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            let diff = cfg.binary_path != new_path;
            cfg.binary_path = new_path;
            diff
        };
        if changed {
            self.shutdown().await?;
        }
        Ok(())
    }

    pub fn cancel_active_boot(&self) {
        let token = match self.active_boot_cancel.lock() {
            Ok(mut g) => g.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if let Some(tok) = token {
            tok.cancel();
        }
    }

    pub async fn active_pid(&self) -> Option<u32> {
        let guard = self.state.read().await;
        let running = guard.as_ref()?;
        running.is_alive().then(|| running.pid()).flatten()
    }

    pub async fn active_endpoint(&self) -> Option<(LlamaLaunchSpec, String)> {
        self.active_endpoint_with_key()
            .await
            .map(|(spec, url, _)| (spec, url))
    }

    pub async fn active_endpoint_with_key(&self) -> Option<(LlamaLaunchSpec, String, String)> {
        let guard = self.state.read().await;
        let running = guard.as_ref()?;
        if !running.is_alive() {
            return None;
        }
        Some((
            running.spec.clone(),
            format!("http://127.0.0.1:{}", running.port),
            running.api_key.clone(),
        ))
    }

    pub async fn try_adopt_warm(&self) -> Option<(LlamaLaunchSpec, u32)> {
        let _gate = self.boot_gate.lock().await;
        let mut guard = self.state.write().await;
        if let Some(running) = guard.as_ref()
            && running.is_alive()
        {
            return running.pid().map(|pid| (running.spec.clone(), pid));
        }
        let adopted = self.probe_and_adopt_warm_lease().await?;
        let info = (adopted.spec.clone(), adopted.pid().unwrap_or(0));
        self.active_pid_atomic.store(info.1, Ordering::Release);
        *guard = Some(adopted);
        Some(info)
    }

    pub async fn shutdown(&self) -> Result<(), CoreError> {
        self.cancel_active_boot();
        let _gate = self.boot_gate.lock().await;
        let mut guard = self.state.write().await;
        let shutdown_timeout = self.config_snapshot().shutdown_timeout;
        if let Some(mut instance) = guard.take() {
            abort_child(&mut instance, shutdown_timeout).await;
        } else if let Some(lease) = read_warm_lease(self.runtime_dir.clone()).await {
            if is_pid_alive_owned(lease.pid)
                && verify_authenticated_server(&self.http_client, lease.port, &lease.llama_api_key)
                    .await
            {
                terminate_pid(lease.pid, shutdown_timeout).await;
            }
            remove_warm_lease(&self.runtime_dir).await;
        }
        self.active_pid_atomic.store(0, Ordering::Release);
        Ok(())
    }

    pub fn kill_active_now(&self) {
        self.cancel_active_boot();
        if let Ok(mut guard) = self.state.try_write()
            && let Some(mut instance) = guard.take()
        {
            instance.eject_on_exit = Arc::new(AtomicBool::new(true));
            drop(instance);
            self.active_pid_atomic.store(0, Ordering::Release);
            return;
        }
        let pid = self.active_pid_atomic.swap(0, Ordering::AcqRel);
        if pid > 0 {
            terminate_pid_now(pid);
            remove_warm_lease_sync(&self.runtime_dir);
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
        let lease = self.acquire_lease(spec, cancel).await?;
        Ok(lease.base_url.clone())
    }

    pub async fn acquire_lease(
        &self,
        spec: LlamaLaunchSpec,
        cancel: &CancellationToken,
    ) -> Result<UpstreamLease, CoreError> {
        if let Some(lease) = self.try_fast_read_lease(&spec, cancel).await? {
            return Ok(lease);
        }

        // Lock ordering is strictly `boot_gate` -> `state` so concurrent same-model cold starts
        // parallelize immediately after boot while cross-model switches drain in-flight readers.
        let _gate = self.lock_boot_gate(cancel).await?;
        if let Some(lease) = self.try_fast_read_lease(&spec, cancel).await? {
            return Ok(lease);
        }

        let mut write_guard = self.lock_state_write(cancel).await?;
        if write_guard.is_none()
            && let Some(adopted) = self.probe_and_adopt_warm_lease().await
        {
            self.active_pid_atomic
                .store(adopted.pid().unwrap_or(0), Ordering::Release);
            *write_guard = Some(adopted);
        }

        let cfg = self.config_snapshot();
        if let Some(running) = write_guard.as_ref() {
            if running.spec == spec && running.is_alive() {
                let url = format!("http://127.0.0.1:{}", running.port);
                let key = running.api_key.clone();
                return Ok(UpstreamLease::managed(url, key, write_guard.downgrade()));
            }
            if let Some(mut old) = write_guard.take() {
                abort_child(&mut old, cfg.shutdown_timeout).await;
                self.active_pid_atomic.store(0, Ordering::Release);
            }
        }

        let instance = self.boot_fresh_instance(&cfg, spec, cancel).await?;
        let url = format!("http://127.0.0.1:{}", instance.port);
        let key = instance.api_key.clone();
        self.active_pid_atomic
            .store(instance.pid().unwrap_or(0), Ordering::Release);
        *write_guard = Some(instance);
        Ok(UpstreamLease::managed(url, key, write_guard.downgrade()))
    }

    async fn try_fast_read_lease(
        &self,
        spec: &LlamaLaunchSpec,
        cancel: &CancellationToken,
    ) -> Result<Option<UpstreamLease>, CoreError> {
        let read_guard = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(CoreError::Cancelled),
            guard = Arc::clone(&self.state).read_owned() => guard,
        };
        if let Some(running) = read_guard.as_ref()
            && &running.spec == spec
            && running.is_alive()
        {
            let url = format!("http://127.0.0.1:{}", running.port);
            let key = running.api_key.clone();
            return Ok(Some(UpstreamLease::managed(url, key, read_guard)));
        }
        Ok(None)
    }

    async fn lock_boot_gate(
        &self,
        cancel: &CancellationToken,
    ) -> Result<tokio::sync::MutexGuard<'_, ()>, CoreError> {
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(CoreError::Cancelled),
            res = tokio::time::timeout(self.lease_wait_timeout, self.boot_gate.lock()) => {
                res.map_err(|_| CoreError::Backend {
                    kind: BackendKind::LlamaServerLocal,
                    message: format!("{BUSY_LEASE_ERR_PREFIX} timed out waiting in model queue"),
                })
            }
        }
    }

    async fn lock_state_write(
        &self,
        cancel: &CancellationToken,
    ) -> Result<tokio::sync::OwnedRwLockWriteGuard<Option<RunningInstance>>, CoreError> {
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(CoreError::Cancelled),
            res = tokio::time::timeout(
                self.lease_wait_timeout,
                Arc::clone(&self.state).write_owned(),
            ) => res.map_err(|_| CoreError::Backend {
                kind: BackendKind::LlamaServerLocal,
                message: format!(
                    "{BUSY_LEASE_ERR_PREFIX} timed out waiting for active streams to finish"
                ),
            }),
        }
    }

    async fn boot_fresh_instance(
        &self,
        cfg: &LlamaServerConfig,
        spec: LlamaLaunchSpec,
        cancel: &CancellationToken,
    ) -> Result<RunningInstance, CoreError> {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        verify_gguf_exists(&spec.model_path).await?;
        if let Some(mmproj) = &spec.mmproj_path {
            verify_gguf_exists(mmproj).await?;
        }
        let port = allocate_localhost_port().await?;
        let mut instance = spawn_llama_child(
            cfg,
            spec,
            port,
            self.runtime_dir.clone(),
            Arc::clone(&self.eject_on_exit),
        )
        .await?;

        let boot_token = CancellationToken::new();
        self.register_boot_token(Some(boot_token.clone()));
        let wait_res =
            wait_until_healthy(&self.http_client, cfg, &mut instance, cancel, &boot_token).await;
        self.register_boot_token(None);
        wait_res?;

        if let Some(pid) = instance.pid() {
            let lease = WarmEngineLease {
                pid,
                port: instance.port,
                spec: instance.spec.clone(),
                llama_api_key: instance.api_key.clone(),
                stderr_path: instance.stderr_path.clone(),
            };
            let _ = write_warm_lease(self.runtime_dir.clone(), lease).await;
        }
        Ok(instance)
    }

    async fn probe_and_adopt_warm_lease(&self) -> Option<RunningInstance> {
        let lease = read_warm_lease(self.runtime_dir.clone()).await?;
        if is_pid_alive_owned(lease.pid)
            && verify_authenticated_server(&self.http_client, lease.port, &lease.llama_api_key)
                .await
        {
            return Some(RunningInstance {
                spec: lease.spec,
                port: lease.port,
                api_key: lease.llama_api_key,
                process: ManagedProcess::Adopted { pid: lease.pid },
                stderr_path: lease.stderr_path,
                runtime_dir: self.runtime_dir.clone(),
                eject_on_exit: Arc::clone(&self.eject_on_exit),
            });
        }
        remove_warm_lease(&self.runtime_dir).await;
        None
    }

    fn config_snapshot(&self) -> LlamaServerConfig {
        match self.config.read() {
            Ok(g) => g.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    fn register_boot_token(&self, token: Option<CancellationToken>) {
        match self.active_boot_cancel.lock() {
            Ok(mut g) => *g = token,
            Err(poisoned) => *poisoned.into_inner() = token,
        }
    }
}
