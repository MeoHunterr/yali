use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex, RwLock as StdRwLock};
use std::time::Duration;

use tokio::sync::{Mutex as AsyncMutex, Notify, RwLock as AsyncRwLock};
use yali_core::{BackendKind, CancellationToken, CoreError};

use crate::llama_auth::{HEALTH_PROBE_TIMEOUT, verify_authenticated_server};
use crate::llama_boot::ShutdownGuard;
use crate::llama_child::{RunningInstance, abort_child};
use crate::llama_lease::{
    default_manager_runtime_dir, probe_and_adopt_warm_lease, read_warm_lease, remove_stale_stderr,
    remove_warm_lease, remove_warm_lease_sync,
};
use crate::llama_pid::{is_pid_alive_owned, terminate_pid, terminate_pid_now};
pub use crate::llama_spec::{LlamaLaunchSpec, LlamaServerConfig, UpstreamLease, VramSaverConfig};

const DEFAULT_LEASE_WAIT_TIMEOUT: Duration = Duration::from_secs(120);
pub(crate) const BUSY_LEASE_ERR_PREFIX: &str = "model server busy:";

pub struct LlamaServerManager {
    config: StdRwLock<LlamaServerConfig>,
    pub(crate) runtime_dir: PathBuf,
    pub(crate) http_client: reqwest::Client,
    pub(crate) boot_gate: AsyncMutex<()>,
    pub(crate) state: Arc<AsyncRwLock<Option<RunningInstance>>>,
    active_boot_cancel: StdMutex<Option<CancellationToken>>,
    pub(crate) shutdown_pending: AtomicUsize,
    pub(crate) shutdown_epoch: AtomicU64,
    pub(crate) shutdown_notify: Notify,
    pub(crate) eject_on_exit: Arc<AtomicBool>,
    pub(crate) active_pid_atomic: AtomicU32,
    active_exe_name: StdMutex<Option<String>>,
    pub(crate) lease_wait_timeout: Duration,
    pub(crate) active_leases: Arc<AtomicUsize>,
    pub(crate) last_activity_unix_ms: Arc<AtomicU64>,
    cpu_threads: AtomicU32,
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
            shutdown_pending: AtomicUsize::new(0),
            shutdown_epoch: AtomicU64::new(0),
            shutdown_notify: Notify::new(),
            eject_on_exit: Arc::new(AtomicBool::new(true)),
            active_pid_atomic: AtomicU32::new(0),
            active_exe_name: StdMutex::new(None),
            lease_wait_timeout: DEFAULT_LEASE_WAIT_TIMEOUT,
            active_leases: Arc::new(AtomicUsize::new(0)),
            last_activity_unix_ms: Arc::new(AtomicU64::new(crate::llama_spec::now_unix_ms_u64())),
            cpu_threads: AtomicU32::new(0),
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

    pub async fn sync_eject_on_exit(&self, enabled: bool) -> bool {
        self.set_eject_on_exit(enabled);
        let guard = self.state.read().await;
        let active = guard.as_ref().filter(|inst| inst.is_alive());
        let is_running = active.is_some();
        if enabled {
            remove_warm_lease(&self.runtime_dir).await;
        } else if let Some(running) = active {
            self.persist_warm_lease(running).await;
        }
        is_running
    }

    pub fn eject_on_exit(&self) -> bool {
        self.eject_on_exit.load(Ordering::Acquire)
    }

    pub fn binary_path(&self) -> PathBuf {
        self.config_snapshot().binary_path
    }

    pub fn runtime_dir(&self) -> &Path {
        &self.runtime_dir
    }

    pub fn active_lease_count(&self) -> usize {
        self.active_leases.load(Ordering::Acquire)
    }

    pub fn set_cpu_threads(&self, threads: Option<u32>) {
        self.cpu_threads
            .store(threads.unwrap_or(0), Ordering::Release);
    }

    pub fn cpu_threads(&self) -> Option<u32> {
        let n = self.cpu_threads.load(Ordering::Acquire);
        (n > 0).then_some(n)
    }

    pub(crate) fn touch_activity(&self) {
        self.last_activity_unix_ms
            .store(crate::llama_spec::now_unix_ms_u64(), Ordering::Release);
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
        let adopted =
            probe_and_adopt_warm_lease(&self.http_client, &self.runtime_dir, &self.eject_on_exit)
                .await?;
        let info = (adopted.spec.clone(), adopted.pid().unwrap_or(0));
        self.record_active_identity(info.1, adopted.expected_exe_name());
        *guard = Some(adopted);
        Some(info)
    }

    pub async fn shutdown(&self) -> Result<(), CoreError> {
        let _shutdown_guard = ShutdownGuard::enter(self);
        self.cancel_active_boot();
        let _gate = self.boot_gate.lock().await;
        let mut guard = self.state.write().await;
        let shutdown_timeout = self.config_snapshot().shutdown_timeout;
        if let Some(mut instance) = guard.take() {
            abort_child(&mut instance, shutdown_timeout).await;
        } else if let Some(lease) = read_warm_lease(self.runtime_dir.clone()).await {
            if is_pid_alive_owned(lease.pid, lease.expected_exe_name.as_deref())
                && verify_authenticated_server(&self.http_client, lease.port, &lease.llama_api_key)
                    .await
            {
                terminate_pid(
                    lease.pid,
                    lease.expected_exe_name.as_deref(),
                    shutdown_timeout,
                )
                .await;
            }
            remove_stale_stderr(&self.runtime_dir, lease.stderr_path.as_deref()).await;
            remove_warm_lease(&self.runtime_dir).await;
        }
        self.record_active_identity(0, None);
        Ok(())
    }

    pub fn kill_active_now(&self) {
        self.cancel_active_boot();
        if let Ok(mut guard) = self.state.try_write()
            && let Some(mut instance) = guard.take()
        {
            instance.eject_on_exit = Arc::new(AtomicBool::new(true));
            drop(instance);
            self.record_active_identity(0, None);
            return;
        }
        let pid = self.active_pid_atomic.swap(0, Ordering::AcqRel);
        let exe_name = match self.active_exe_name.lock() {
            Ok(mut g) => g.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if pid > 0 {
            terminate_pid_now(pid, exe_name.as_deref());
            remove_warm_lease_sync(&self.runtime_dir);
        }
    }

    pub(crate) fn record_active_identity(&self, pid: u32, exe_name: Option<String>) {
        self.active_pid_atomic.store(pid, Ordering::Release);
        match self.active_exe_name.lock() {
            Ok(mut g) => *g = exe_name,
            Err(poisoned) => *poisoned.into_inner() = exe_name,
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

    pub(crate) fn config_snapshot(&self) -> LlamaServerConfig {
        let mut cfg = match self.config.read() {
            Ok(g) => g.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        if let Some(threads) = self.cpu_threads()
            && !cfg.extra_args.iter().any(|a| a == "--threads" || a == "-t")
        {
            cfg.extra_args.push("--threads".to_owned());
            cfg.extra_args.push(threads.to_string());
        }
        cfg
    }

    pub(crate) fn register_boot_token(&self, token: Option<CancellationToken>) {
        match self.active_boot_cancel.lock() {
            Ok(mut g) => *g = token,
            Err(poisoned) => *poisoned.into_inner() = token,
        }
    }
}
