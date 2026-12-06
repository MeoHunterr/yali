use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::process::{Child, Command};
use yali_core::{BackendKind, CoreError};

use crate::llama_auth::{
    generate_internal_api_key, generate_stderr_nonce, open_stderr_log_file, read_stderr_tail,
};
use crate::llama_lease::{
    remove_stale_stderr, remove_stale_stderr_sync, remove_warm_lease, remove_warm_lease_sync,
};
use crate::llama_pid::{is_pid_alive_owned, terminate_pid, terminate_pid_now};
use crate::llama_spec::{LlamaLaunchSpec, LlamaServerConfig};
use crate::process_env::{
    resolve_companion_library_env, resolve_llama_server_binary, scrub_sensitive_env,
};

pub(crate) enum ManagedProcess {
    Spawned(Box<StdMutex<Child>>),
    Adopted {
        pid: u32,
        expected_exe_name: Option<String>,
    },
}

pub(crate) struct RunningInstance {
    pub spec: LlamaLaunchSpec,
    pub port: u16,
    pub api_key: String,
    pub process: ManagedProcess,
    pub stderr_path: Option<PathBuf>,
    pub runtime_dir: PathBuf,
    pub eject_on_exit: Arc<AtomicBool>,
    pub promoted: bool,
}

impl fmt::Debug for RunningInstance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunningInstance")
            .field("spec", &self.spec)
            .field("port", &self.port)
            .field("api_key", &"<redacted>")
            .field("pid", &self.pid())
            .field("stderr_path", &self.stderr_path)
            .finish()
    }
}

impl RunningInstance {
    pub(crate) fn pid(&self) -> Option<u32> {
        match &self.process {
            ManagedProcess::Spawned(child) => lock_child(child).id(),
            ManagedProcess::Adopted { pid, .. } => Some(*pid),
        }
    }

    pub(crate) fn expected_exe_name(&self) -> Option<String> {
        match &self.process {
            ManagedProcess::Spawned(_) => self.pid().and_then(crate::llama_pid::read_pid_exe_name),
            ManagedProcess::Adopted {
                expected_exe_name, ..
            } => expected_exe_name.clone(),
        }
    }

    pub(crate) fn is_alive(&self) -> bool {
        match &self.process {
            ManagedProcess::Spawned(child) => matches!(lock_child(child).try_wait(), Ok(None)),
            ManagedProcess::Adopted {
                pid,
                expected_exe_name,
            } => is_pid_alive_owned(*pid, expected_exe_name.as_deref()),
        }
    }
}

impl Drop for RunningInstance {
    fn drop(&mut self) {
        // Always reap an unpromoted child if its boot future was dropped early, even when
        // `eject_on_exit == false`, so half-booted instances never orphan VRAM.
        if !self.promoted || self.eject_on_exit.load(Ordering::Acquire) {
            match &self.process {
                ManagedProcess::Spawned(child) => {
                    let _ = lock_child(child).start_kill();
                }
                ManagedProcess::Adopted {
                    pid,
                    expected_exe_name,
                } => terminate_pid_now(*pid, expected_exe_name.as_deref()),
            }
            remove_stale_stderr_sync(&self.runtime_dir, self.stderr_path.as_deref());
            if self.promoted {
                remove_warm_lease_sync(&self.runtime_dir);
            }
        }
    }
}

fn lock_child(child: &StdMutex<Child>) -> std::sync::MutexGuard<'_, Child> {
    match child.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

pub(crate) async fn check_child_alive(
    instance: &mut RunningInstance,
    shutdown_timeout: Duration,
) -> Result<(), CoreError> {
    let poll = match &instance.process {
        ManagedProcess::Spawned(child) => lock_child(child).try_wait(),
        ManagedProcess::Adopted {
            pid,
            expected_exe_name,
        } => {
            return if is_pid_alive_owned(*pid, expected_exe_name.as_deref()) {
                Ok(())
            } else {
                Err(CoreError::Backend {
                    kind: BackendKind::LlamaServerLocal,
                    message: "adopted llama-server process exited".to_owned(),
                })
            };
        }
    };
    match poll {
        Ok(Some(status)) => {
            let stderr = match &instance.stderr_path {
                Some(path) => read_stderr_tail(path).await,
                None => String::new(),
            };
            remove_stale_stderr(&instance.runtime_dir, instance.stderr_path.as_deref()).await;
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

struct SpawnPrep {
    resolved_bin: PathBuf,
    lib_env: Option<(&'static str, OsString)>,
    api_key: String,
    stderr_path: Option<PathBuf>,
    stderr_stdio: Stdio,
}

pub(crate) async fn spawn_llama_child(
    config: &LlamaServerConfig,
    spec: LlamaLaunchSpec,
    port: u16,
    runtime_dir: PathBuf,
    eject_on_exit: Arc<AtomicBool>,
) -> Result<RunningInstance, CoreError> {
    let configured_bin = config.binary_path.clone();
    let rt_for_prep = runtime_dir.clone();
    let prep =
        tokio::task::spawn_blocking(move || prepare_spawn(&configured_bin, &rt_for_prep, port))
            .await
            .map_err(|err| CoreError::Backend {
                kind: BackendKind::LlamaServerLocal,
                message: format!("spawn preparation task failed: {err}"),
            })??;

    // Spawn on the Tokio runtime worker thread (not `spawn_blocking`) so Linux `PR_SET_PDEATHSIG`
    // tracks a process-lifetime worker thread rather than an idle-reaped blocking pool thread.
    let SpawnPrep {
        resolved_bin,
        lib_env,
        api_key,
        stderr_path,
        stderr_stdio,
    } = prep;
    let mut cmd = build_llama_command(
        config,
        &spec,
        port,
        &resolved_bin,
        lib_env.as_ref(),
        &api_key,
        stderr_stdio,
        eject_on_exit.load(Ordering::Acquire),
    );
    let child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            remove_stale_stderr(&runtime_dir, stderr_path.as_deref()).await;
            return Err(CoreError::Backend {
                kind: BackendKind::LlamaServerLocal,
                message: format!("failed to spawn {}: {err}", resolved_bin.display()),
            });
        }
    };

    Ok(RunningInstance {
        spec,
        port,
        api_key,
        process: ManagedProcess::Spawned(Box::new(StdMutex::new(child))),
        stderr_path,
        runtime_dir,
        eject_on_exit,
        promoted: false,
    })
}

fn prepare_spawn(
    configured_bin: &Path,
    runtime_dir: &Path,
    port: u16,
) -> Result<SpawnPrep, CoreError> {
    let resolved_bin = resolve_llama_server_binary(configured_bin).ok_or_else(|| {
        CoreError::Backend {
            kind: BackendKind::LlamaServerLocal,
            message: format!(
                "llama-server binary not found ({}); install it in Settings or select a binary path",
                configured_bin.display()
            ),
        }
    })?;
    let lib_env = resolve_companion_library_env(&resolved_bin);
    let api_key = generate_internal_api_key()?;
    let stderr_nonce = generate_stderr_nonce()?;
    let (stderr_path, stderr_stdio) = open_stderr_log_file(runtime_dir, port, &stderr_nonce);
    Ok(SpawnPrep {
        resolved_bin,
        lib_env,
        api_key,
        stderr_path,
        stderr_stdio,
    })
}

#[allow(clippy::too_many_arguments)]
fn build_llama_command(
    config: &LlamaServerConfig,
    spec: &LlamaLaunchSpec,
    port: u16,
    resolved_bin: &Path,
    lib_env: Option<&(&'static str, OsString)>,
    api_key: &str,
    stderr_stdio: Stdio,
    bind_parent_death: bool,
) -> Command {
    let mut cmd = Command::new(resolved_bin);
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
    scrub_sensitive_env(&mut cmd);
    cmd.env("LLAMA_API_KEY", api_key);
    if let Some((env_key, joined)) = lib_env {
        cmd.env(env_key, joined);
    }
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(target_os = "linux")]
    if bind_parent_death {
        configure_linux_pdeathsig(&mut cmd);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = bind_parent_death;
    cmd
}

#[cfg(target_os = "linux")]
fn configure_linux_pdeathsig(cmd: &mut Command) {
    let parent_pid = std::process::id() as libc::pid_t;
    // SAFETY: `pre_exec` runs between `fork` and `exec` in the child; only async-signal-safe
    // syscalls (`prctl`, `getppid`, `_exit`) are called and no heap allocations occur.
    #[allow(unsafe_code)]
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGTERM as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            ) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() != parent_pid {
                libc::_exit(1);
            }
            Ok(())
        });
    }
}

pub(crate) async fn abort_child(instance: &mut RunningInstance, timeout: Duration) {
    match &instance.process {
        ManagedProcess::Spawned(child_lock) => {
            #[cfg(unix)]
            if let Some(pid) = lock_child(child_lock).id() {
                crate::llama_pid::signal_pid_sync(pid, libc::SIGTERM);
            }
            #[cfg(not(unix))]
            let _ = lock_child(child_lock).start_kill();
            if !wait_spawned_exit(child_lock, timeout).await {
                let _ = lock_child(child_lock).start_kill();
                let _ = wait_spawned_exit(child_lock, Duration::from_secs(1)).await;
            }
        }
        ManagedProcess::Adopted {
            pid,
            expected_exe_name,
        } => terminate_pid(*pid, expected_exe_name.as_deref(), timeout).await,
    }
    remove_stale_stderr(&instance.runtime_dir, instance.stderr_path.as_deref()).await;
    remove_warm_lease(&instance.runtime_dir).await;
}

async fn wait_spawned_exit(child_lock: &StdMutex<Child>, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if matches!(lock_child(child_lock).try_wait(), Ok(Some(_)) | Err(_)) {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
