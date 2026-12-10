//! The common-cursor daemon.
//!
//! The only crate that knows every other one: it detects the platform, runs capture (sender
//! side) and [`cc_core::floor::Floor`] (receiver side), talks to peers and the coordinator
//! through `cc-net`, feeds ghosts to `cc-overlay` and serves `cc-ipc` clients
//! (PLAN.md §3.2–§3.3).
//!
//! All state lives in one actor task (see `actor`), so events are handled strictly in order.
//! [`start`] gives a [`Handle`] (used by the IPC server and by in-process tests); [`run`] is
//! the full process: runtime thread, IPC socket, signals, overlay on the main thread.
//!
//! Capture backends must make `Capture::next` cancel-safe: the actor waits on it together
//! with its inbox and drops the future when a message wins.

mod actor;
mod config;
pub mod fake;
mod handle;
pub mod ipc_server;
mod owner;
mod receiver;
mod sender;
mod session;

use std::path::PathBuf;

use cc_core::platform::Platform;
use tracing::{info, warn};

pub use cc_net::RelayConfig;
pub use config::Config;
pub use handle::{Handle, start};
pub use sender::EMERGENCY_CHORD;

/// A platform detector (PLAN.md §5.3).
type Detector = fn() -> Option<Box<dyn Platform>>;

/// Platform detectors, tried in order.
const DETECTORS: &[Detector] = &[cc_platform_wayland::detect];

/// The first platform backend that works here.
#[must_use]
pub fn detect_platform() -> Option<Box<dyn Platform>> {
    DETECTORS.iter().find_map(|d| d())
}

/// Run the daemon process until SIGINT/SIGTERM: a Tokio runtime on a spawned thread does the
/// work; the calling (main) thread runs the overlay unless `overlay` is `false` or the desktop
/// has none.
///
/// # Errors
/// Startup failures (key, endpoint, socket already in use).
pub fn run(config: Config, socket: PathBuf, overlay: bool) -> anyhow::Result<()> {
    let (ghosts_tx, ghosts_rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || -> anyhow::Result<()> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        rt.block_on(async move {
            let handle = start(config, detect_platform(), Some(ghosts_tx)).await?;
            let ipc = ipc_server::serve(&socket, handle.clone()).await;
            let ipc = match ipc {
                Ok(t) => t,
                Err(e) => {
                    handle.shutdown().await;
                    return Err(e);
                }
            };
            info!(socket = %socket.display(), device = %handle.device(), "daemon ready");
            wait_for_signal().await?;
            ipc.abort();
            handle.shutdown().await;
            let _ = std::fs::remove_file(&socket);
            Ok(())
        })
    });
    if overlay {
        if let Err(e) = cc_overlay::run(ghosts_rx) {
            warn!("no ghost overlay: {e:#}");
        }
    } else {
        drop(ghosts_rx);
    }
    worker
        .join()
        .map_err(|_| anyhow::anyhow!("daemon thread panicked"))?
}

/// Wait for SIGINT or SIGTERM.
async fn wait_for_signal() -> anyhow::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    tokio::select! {
        _ = term.recv() => info!("SIGTERM"),
        _ = int.recv() => info!("SIGINT"),
    }
    Ok(())
}
