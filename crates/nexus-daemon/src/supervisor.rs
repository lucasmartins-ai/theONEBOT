//! Sidecar process supervisor (exponential backoff, memory-only IPC token
//! injection, self-heal restart hook, and clean shutdown on daemon exit).

use std::path::PathBuf;
use std::time::Duration;

use nexus_security::Secret;
use tokio::process::Command;
use tokio::sync::{mpsc, watch};

/// Supervises a sidecar binary (`sidecars/whatsapp-go/nexus-whatsapp`) until
/// `shutdown` fires, injecting `NEXUS_IPC_SOCKET` and `NEXUS_IPC_TOKEN` solely
/// via environment variables.
pub async fn supervise_sidecar(
    name: &'static str,
    binary: PathBuf,
    socket_path: PathBuf,
    ipc_token: Secret,
    shutdown: watch::Receiver<bool>,
) {
    let (_tx, rx) = mpsc::channel(1);
    supervise_sidecar_with_restart(name, binary, socket_path, ipc_token, shutdown, rx).await;
}

/// Supervises a sidecar binary with an explicit self-heal restart channel.
/// Receiving a signal on `restart_rx` terminates the current child cleanly and
/// respawns it immediately with reset backoff.
pub async fn supervise_sidecar_with_restart(
    name: &'static str,
    binary: PathBuf,
    socket_path: PathBuf,
    ipc_token: Secret,
    mut shutdown: watch::Receiver<bool>,
    mut restart_rx: mpsc::Receiver<()>,
) {
    let mut backoff = Duration::from_secs(2);
    let max_backoff = Duration::from_secs(60);

    loop {
        if *shutdown.borrow() {
            break;
        }
        if !binary.is_file() {
            tracing::warn!(
                sidecar = name,
                path = %binary.display(),
                "sidecar binary not built yet; skipping supervision"
            );
            return;
        }

        // Drain any stale restart signals queued while the previous child was
        // exiting or backing off so a freshly spawned sidecar is never killed immediately.
        while restart_rx.try_recv().is_ok() {}

        tracing::info!(sidecar = name, path = %binary.display(), "starting sidecar");
        let mut cmd = Command::new(&binary);
        cmd.env("NEXUS_IPC_SOCKET", &socket_path)
            .env("NEXUS_IPC_TOKEN", ipc_token.expose())
            .kill_on_drop(true);

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                tracing::error!(sidecar = name, error = %e, "failed to spawn sidecar");
                tokio::select! {
                    _ = shutdown.changed() => break,
                    _ = tokio::time::sleep(backoff) => {}
                }
                backoff = (backoff * 2).min(max_backoff);
                continue;
            }
        };

        let started = std::time::Instant::now();
        tokio::select! {
            _ = shutdown.changed() => {
                tracing::info!(sidecar = name, "stopping sidecar for shutdown");
                let _ = child.start_kill();
                let _ = child.wait().await;
                break;
            }
            Some(()) = restart_rx.recv() => {
                tracing::warn!(sidecar = name, "self-heal requested sidecar restart");
                let _ = child.start_kill();
                let _ = child.wait().await;
                // Drain any queued duplicate restart pings so we only respawn once.
                while restart_rx.try_recv().is_ok() {}
                backoff = Duration::from_secs(2);
                tokio::select! {
                    _ = shutdown.changed() => break,
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                }
            }
            status = child.wait() => {
                if started.elapsed() > Duration::from_secs(60) {
                    backoff = Duration::from_secs(2);
                }
                tracing::warn!(sidecar = name, ?status, retry_in_secs = backoff.as_secs(), "sidecar exited; restarting");
                tokio::select! {
                    _ = shutdown.changed() => break,
                    _ = tokio::time::sleep(backoff) => {}
                }
                backoff = (backoff * 2).min(max_backoff);
            }
        }
    }
}
