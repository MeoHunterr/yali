use std::ffi::OsString;
use std::path::Path;
use std::process::Stdio;

use tokio::process::Command;
use yali_core::KvCacheQuant;

use crate::llama_spec::{LlamaLaunchSpec, LlamaServerConfig};
use crate::process_env::scrub_sensitive_env;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_llama_command(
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
        .arg("--flash-attn")
        .arg(if spec.effective_flash_attention() {
            "on"
        } else {
            "off"
        });
    if spec.kv_cache_quant != KvCacheQuant::F16 {
        let kv_arg = spec.kv_cache_quant.as_cli_arg();
        cmd.args(["--cache-type-k", kv_arg, "--cache-type-v", kv_arg]);
    }
    cmd.args(&config.extra_args)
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
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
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
