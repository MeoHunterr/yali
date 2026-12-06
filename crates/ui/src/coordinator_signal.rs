use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Notify, mpsc};

use crate::message::CoordinatorCommand;

pub(crate) fn spawn_os_signal_handler(
    cmd_tx: mpsc::UnboundedSender<CoordinatorCommand>,
    shutdown_done: Arc<Notify>,
) {
    tokio::spawn(async move {
        if !wait_for_os_shutdown_signal().await {
            return;
        }
        trigger_graceful_shutdown(&cmd_tx, &shutdown_done, Duration::from_secs(6)).await;
        // Allow `iced::exit()` a short window to close cleanly before enforcing process termination.
        tokio::time::sleep(Duration::from_millis(500)).await;
        std::process::exit(0);
    });
}

pub(crate) async fn trigger_graceful_shutdown(
    cmd_tx: &mpsc::UnboundedSender<CoordinatorCommand>,
    shutdown_done: &Notify,
    wait_timeout: Duration,
) {
    // Enable `Notified` BEFORE sending `ShutdownForExit` so a fast coordinator completion
    // cannot wake before registration and stall until `wait_timeout`.
    let notified = shutdown_done.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    if cmd_tx.send(CoordinatorCommand::ShutdownForExit).is_ok() {
        let _ = tokio::time::timeout(wait_timeout, notified).await;
    }
}

#[cfg(unix)]
async fn wait_for_os_shutdown_signal() -> bool {
    use tokio::signal::unix::{SignalKind, signal};

    let mut sigterm = match signal(SignalKind::terminate()) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let mut sigint = match signal(SignalKind::interrupt()) {
        Ok(s) => s,
        Err(_) => return false,
    };
    tokio::select! {
        _ = sigterm.recv() => true,
        _ = sigint.recv() => true,
    }
}

#[cfg(not(unix))]
async fn wait_for_os_shutdown_signal() -> bool {
    tokio::signal::ctrl_c().await.is_ok()
}
