use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use yali_core::CoreError;

use crate::llama_child::abort_child;
use crate::llama_lease::{remove_warm_lease, validated_stderr_path};
use crate::llama_process::LlamaServerManager;
use crate::llama_spec::now_unix_ms_u64;

const MAX_STDERR_TAIL_BYTES: i64 = 16_384;

impl LlamaServerManager {
    pub async fn evict_if_idle(&self, ttl: Duration) -> Result<bool, CoreError> {
        if ttl.is_zero() || self.active_leases.load(Ordering::Acquire) > 0 {
            return Ok(false);
        }
        let ttl_ms = u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX);
        let elapsed_ms =
            now_unix_ms_u64().saturating_sub(self.last_activity_unix_ms.load(Ordering::Acquire));
        if elapsed_ms < ttl_ms {
            return Ok(false);
        }

        let Ok(_gate) = self.boot_gate.try_lock() else {
            return Ok(false);
        };
        // Non-blocking write lock guarantees we never stall or evict while any active stream holds a read lease.
        let Ok(mut guard) = self.state.try_write() else {
            return Ok(false);
        };
        if self.active_leases.load(Ordering::Acquire) > 0 {
            return Ok(false);
        }
        let recheck_ms =
            now_unix_ms_u64().saturating_sub(self.last_activity_unix_ms.load(Ordering::Acquire));
        if recheck_ms < ttl_ms {
            return Ok(false);
        }
        let Some(mut instance) = guard.take() else {
            return Ok(false);
        };
        let shutdown_timeout = self.config_snapshot().shutdown_timeout;
        abort_child(&mut instance, shutdown_timeout).await;
        remove_warm_lease(&self.runtime_dir).await;
        self.record_active_identity(0, None);
        Ok(true)
    }

    pub async fn read_stderr_tail(&self, max_lines: usize) -> Option<String> {
        let active_path = {
            let guard = self.state.read().await;
            guard.as_ref().and_then(|inst| inst.stderr_path.clone())
        };
        let runtime_dir = self.runtime_dir.clone();
        let line_cap = max_lines.clamp(1, 200);
        tokio::task::spawn_blocking(move || {
            let target = active_path
                .and_then(|p| validated_stderr_path(&runtime_dir, &p))
                .or_else(|| find_latest_stderr_log(&runtime_dir))?;
            read_tail_lines_sync(&target, line_cap)
        })
        .await
        .ok()
        .flatten()
    }
}

fn find_latest_stderr_log(runtime_dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(runtime_dir).ok()?;
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(valid) = validated_stderr_path(runtime_dir, &path) else {
            continue;
        };
        let Ok(meta) = std::fs::symlink_metadata(&valid) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        if best.as_ref().is_none_or(|(prev, _)| mtime > *prev) {
            best = Some((mtime, valid));
        }
    }
    best.map(|(_, path)| path)
}

fn read_tail_lines_sync(path: &Path, max_lines: usize) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts.open(path).ok()?;
    let _ = file
        .seek(SeekFrom::End(-MAX_STDERR_TAIL_BYTES))
        .or_else(|_| file.seek(SeekFrom::Start(0)));
    let mut buf = Vec::new();
    file.take(MAX_STDERR_TAIL_BYTES as u64)
        .read_to_end(&mut buf)
        .ok()?;
    let text = String::from_utf8_lossy(&buf);
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return None;
    }
    let start = lines.len().saturating_sub(max_lines);
    Some(lines[start..].join("\n"))
}
