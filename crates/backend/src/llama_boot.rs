use std::sync::Arc;
use std::sync::atomic::Ordering;

use yali_core::{BackendKind, CancellationToken, CoreError};

use crate::llama_auth::wait_until_healthy;
use crate::llama_child::{
    RunningInstance, abort_child, allocate_localhost_port, spawn_llama_child, verify_gguf_exists,
};
use crate::llama_lease::{WarmEngineLease, probe_and_adopt_warm_lease, write_warm_lease};
use crate::llama_process::{BUSY_LEASE_ERR_PREFIX, LlamaServerManager};
use crate::llama_spec::{LlamaLaunchSpec, LlamaServerConfig, UpstreamLease};

impl LlamaServerManager {
    pub async fn acquire_lease(
        &self,
        mut spec: LlamaLaunchSpec,
        cancel: &CancellationToken,
    ) -> Result<UpstreamLease, CoreError> {
        if spec.cpu_threads.is_none() {
            spec.cpu_threads = self.cpu_threads();
        }
        let entry_epoch = self.shutdown_epoch.load(Ordering::SeqCst);
        if self.is_shutdown_requested(entry_epoch) {
            return Err(CoreError::Cancelled);
        }
        let deadline = tokio::time::Instant::now() + self.lease_wait_timeout;
        if let Some(lease) = self
            .try_fast_read_lease(&spec, cancel, deadline, entry_epoch)
            .await?
        {
            return Ok(lease);
        }

        // Lock ordering is strictly `boot_gate` -> `state` so concurrent same-model cold starts
        // parallelize immediately after boot while cross-model switches drain in-flight readers.
        let _gate = self.lock_boot_gate(cancel, deadline, entry_epoch).await?;
        if cancel.is_cancelled() || self.is_shutdown_requested(entry_epoch) {
            return Err(CoreError::Cancelled);
        }
        self.ensure_deadline_remaining(deadline, "timed out waiting for model server")?;
        if let Some(lease) = self
            .try_fast_read_lease(&spec, cancel, deadline, entry_epoch)
            .await?
        {
            return Ok(lease);
        }

        self.acquire_under_write_lock(spec, cancel, deadline, entry_epoch)
            .await
    }

    async fn acquire_under_write_lock(
        &self,
        spec: LlamaLaunchSpec,
        cancel: &CancellationToken,
        deadline: tokio::time::Instant,
        entry_epoch: u64,
    ) -> Result<UpstreamLease, CoreError> {
        let mut write_guard = self.lock_state_write(cancel, deadline, entry_epoch).await?;
        if cancel.is_cancelled() || self.is_shutdown_requested(entry_epoch) {
            return Err(CoreError::Cancelled);
        }
        if write_guard.is_none() {
            let adopted = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(CoreError::Cancelled),
                () = self.wait_for_shutdown(entry_epoch) => return Err(CoreError::Cancelled),
                res = probe_and_adopt_warm_lease(
                    &self.http_client,
                    &self.runtime_dir,
                    &self.eject_on_exit,
                ) => res,
            };
            if let Some(adopted) = adopted {
                self.record_active_identity(
                    adopted.pid().unwrap_or(0),
                    adopted.expected_exe_name(),
                );
                *write_guard = Some(adopted);
            }
        }
        if cancel.is_cancelled() || self.is_shutdown_requested(entry_epoch) {
            return Err(CoreError::Cancelled);
        }

        let cfg = self.config_snapshot();
        if let Some(running) = write_guard.as_ref() {
            if running.spec == spec && running.is_alive() {
                return Ok(self.managed_lease(
                    running.port,
                    running.api_key.clone(),
                    write_guard.downgrade(),
                ));
            }
            if let Some(mut old) = write_guard.take() {
                abort_child(&mut old, cfg.shutdown_timeout).await;
                self.record_active_identity(0, None);
            }
        }

        let instance = self
            .boot_fresh_instance(&cfg, spec, cancel, entry_epoch)
            .await?;
        let (port, key) = (instance.port, instance.api_key.clone());
        self.record_active_identity(instance.pid().unwrap_or(0), instance.expected_exe_name());
        self.touch_activity();
        *write_guard = Some(instance);
        Ok(self.managed_lease(port, key, write_guard.downgrade()))
    }

    fn managed_lease(
        &self,
        port: u16,
        key: String,
        guard: tokio::sync::OwnedRwLockReadGuard<Option<RunningInstance>>,
    ) -> UpstreamLease {
        UpstreamLease::managed(
            format!("http://127.0.0.1:{port}"),
            key,
            guard,
            Arc::clone(&self.active_leases),
            Arc::clone(&self.last_activity_unix_ms),
        )
    }

    async fn try_fast_read_lease(
        &self,
        spec: &LlamaLaunchSpec,
        cancel: &CancellationToken,
        deadline: tokio::time::Instant,
        entry_epoch: u64,
    ) -> Result<Option<UpstreamLease>, CoreError> {
        let read_guard = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(CoreError::Cancelled),
            () = self.wait_for_shutdown(entry_epoch) => return Err(CoreError::Cancelled),
            res = tokio::time::timeout_at(deadline, Arc::clone(&self.state).read_owned()) => {
                res.map_err(|_| busy_lease_error("timed out waiting for model server"))?
            }
        };
        if cancel.is_cancelled() || self.is_shutdown_requested(entry_epoch) {
            return Err(CoreError::Cancelled);
        }
        if let Some(running) = read_guard.as_ref()
            && &running.spec == spec
            && running.is_alive()
        {
            return Ok(Some(self.managed_lease(
                running.port,
                running.api_key.clone(),
                read_guard,
            )));
        }
        Ok(None)
    }

    pub(crate) async fn lock_boot_gate(
        &self,
        cancel: &CancellationToken,
        deadline: tokio::time::Instant,
        entry_epoch: u64,
    ) -> Result<tokio::sync::MutexGuard<'_, ()>, CoreError> {
        self.ensure_deadline_remaining(deadline, "timed out waiting in model queue")?;
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(CoreError::Cancelled),
            () = self.wait_for_shutdown(entry_epoch) => Err(CoreError::Cancelled),
            res = tokio::time::timeout_at(deadline, self.boot_gate.lock()) => {
                res.map_err(|_| busy_lease_error("timed out waiting in model queue"))
            }
        }
    }

    pub(crate) async fn lock_state_write(
        &self,
        cancel: &CancellationToken,
        deadline: tokio::time::Instant,
        entry_epoch: u64,
    ) -> Result<tokio::sync::OwnedRwLockWriteGuard<Option<RunningInstance>>, CoreError> {
        self.ensure_deadline_remaining(deadline, "timed out waiting for active streams to finish")?;
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(CoreError::Cancelled),
            () = self.wait_for_shutdown(entry_epoch) => Err(CoreError::Cancelled),
            res = tokio::time::timeout_at(deadline, Arc::clone(&self.state).write_owned()) => {
                res.map_err(|_| busy_lease_error("timed out waiting for active streams to finish"))
            }
        }
    }

    fn ensure_deadline_remaining(
        &self,
        deadline: tokio::time::Instant,
        detail: &str,
    ) -> Result<(), CoreError> {
        if !self.lease_wait_timeout.is_zero() && tokio::time::Instant::now() >= deadline {
            return Err(busy_lease_error(detail));
        }
        Ok(())
    }

    async fn wait_for_shutdown(&self, entry_epoch: u64) {
        loop {
            let notified = self.shutdown_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.is_shutdown_requested(entry_epoch) {
                return;
            }
            notified.await;
        }
    }

    async fn boot_fresh_instance(
        &self,
        cfg: &LlamaServerConfig,
        spec: LlamaLaunchSpec,
        cancel: &CancellationToken,
        entry_epoch: u64,
    ) -> Result<RunningInstance, CoreError> {
        let boot_token = CancellationToken::new();
        // Register `boot_token` BEFORE re-checking `shutdown_pending`/`shutdown_epoch` so a
        // concurrent `shutdown()` either cancels `boot_token` or is observed immediately here.
        let _boot_guard = BootTokenGuard::register(self, boot_token.clone());
        let aborted = || {
            cancel.is_cancelled()
                || boot_token.is_cancelled()
                || self.is_shutdown_requested(entry_epoch)
        };
        if aborted() {
            return Err(CoreError::Cancelled);
        }
        verify_gguf_exists(&spec.model_path).await?;
        if let Some(mmproj) = &spec.mmproj_path {
            verify_gguf_exists(mmproj).await?;
        }
        let port = allocate_localhost_port().await?;
        if aborted() {
            return Err(CoreError::Cancelled);
        }
        let mut instance = spawn_llama_child(
            cfg,
            spec,
            port,
            self.runtime_dir.clone(),
            Arc::clone(&self.eject_on_exit),
        )
        .await?;

        wait_until_healthy(&self.http_client, cfg, &mut instance, cancel, &boot_token).await?;
        if aborted() {
            abort_child(&mut instance, cfg.shutdown_timeout).await;
            return Err(CoreError::Cancelled);
        }
        self.persist_warm_lease(&instance).await;
        if aborted() {
            abort_child(&mut instance, cfg.shutdown_timeout).await;
            return Err(CoreError::Cancelled);
        }
        instance.promoted = true;
        Ok(instance)
    }

    pub(crate) async fn persist_warm_lease(&self, instance: &RunningInstance) {
        if let Some(pid) = instance.pid() {
            let expected_exe_name = instance.expected_exe_name().or_else(|| {
                self.config_snapshot()
                    .binary_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_owned)
            });
            let lease = WarmEngineLease {
                pid,
                port: instance.port,
                spec: instance.spec.clone(),
                llama_api_key: instance.api_key.clone(),
                stderr_path: instance.stderr_path.clone(),
                expected_exe_name,
            };
            let _ = write_warm_lease(self.runtime_dir.clone(), lease).await;
        }
    }

    pub(crate) fn is_shutdown_requested(&self, entry_epoch: u64) -> bool {
        self.shutdown_pending.load(Ordering::SeqCst) > 0
            || self.shutdown_epoch.load(Ordering::SeqCst) != entry_epoch
    }
}

fn busy_lease_error(detail: &str) -> CoreError {
    CoreError::Backend {
        kind: BackendKind::LlamaServerLocal,
        message: format!("{BUSY_LEASE_ERR_PREFIX} {detail}"),
    }
}

pub(crate) struct ShutdownGuard<'a>(&'a LlamaServerManager);

impl<'a> ShutdownGuard<'a> {
    pub(crate) fn enter(mgr: &'a LlamaServerManager) -> Self {
        mgr.shutdown_pending.fetch_add(1, Ordering::SeqCst);
        mgr.shutdown_epoch.fetch_add(1, Ordering::SeqCst);
        mgr.shutdown_notify.notify_waiters();
        Self(mgr)
    }
}

impl Drop for ShutdownGuard<'_> {
    fn drop(&mut self) {
        self.0.shutdown_pending.fetch_sub(1, Ordering::SeqCst);
    }
}

struct BootTokenGuard<'a>(&'a LlamaServerManager);

impl<'a> BootTokenGuard<'a> {
    fn register(mgr: &'a LlamaServerManager, token: CancellationToken) -> Self {
        mgr.register_boot_token(Some(token));
        Self(mgr)
    }
}

impl Drop for BootTokenGuard<'_> {
    fn drop(&mut self) {
        self.0.register_boot_token(None);
    }
}
