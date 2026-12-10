//! The IPC server: newline-delimited JSON on a Unix socket (PLAN.md §9), mode 0600, same Unix
//! user only.

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

use anyhow::{Context, bail};
use cc_ipc::{Request, RequestBody, Response, ResponseBody};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use tracing::{debug, warn};

use crate::Handle;

/// Bind the socket at `path` and serve clients until the returned task is aborted.
///
/// # Errors
/// Another daemon already listens there, or the socket cannot be created.
pub async fn serve(path: &Path, handle: Handle) -> anyhow::Result<JoinHandle<()>> {
    if path.exists() {
        if UnixStream::connect(path).await.is_ok() {
            bail!("a daemon is already running ({})", path.display());
        }
        std::fs::remove_file(path).with_context(|| format!("removing stale {}", path.display()))?;
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let listener =
        UnixListener::bind(path).with_context(|| format!("binding {}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    let uid = std::fs::metadata("/proc/self")?.uid();
    Ok(tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    match stream.peer_cred() {
                        Ok(c) if c.uid() == uid => {}
                        other => {
                            warn!("refusing IPC client of another user: {other:?}");
                            continue;
                        }
                    }
                    tokio::spawn(client(stream, handle.clone()));
                }
                Err(e) => warn!("IPC accept: {e}"),
            }
        }
    }))
}

/// Serve one client connection.
async fn client(stream: UnixStream, handle: Handle) {
    let (r, mut w) = stream.into_split();
    let mut lines = BufReader::new(r).lines();
    loop {
        let line = match lines.next_line().await {
            Ok(Some(l)) => l,
            Ok(None) => return,
            Err(e) => {
                debug!("IPC read: {e}");
                return;
            }
        };
        let (id, result, events) = match serde_json::from_str::<Request>(&line) {
            Err(e) => (
                0,
                ResponseBody::Error {
                    message: format!("malformed request: {e}"),
                },
                None,
            ),
            Ok(Request {
                id,
                body: RequestBody::Subscribe,
            }) => (id, ResponseBody::Ok, Some(handle.subscribe())),
            Ok(Request { id, body }) => (id, handle.request(body).await, None),
        };
        if write_line(&mut w, &Response { id, result }).await.is_err() {
            return;
        }
        if let Some(mut events) = events {
            // Event stream from now on; stop when the client goes away.
            loop {
                tokio::select! {
                    ev = events.recv() => match ev {
                        Ok(ev) => {
                            if write_line(&mut w, &ev).await.is_err() {
                                return;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(n)) => {
                            warn!("IPC subscriber lagged, {n} events dropped");
                        }
                        Err(broadcast::error::RecvError::Closed) => return,
                    },
                    l = lines.next_line() => if !matches!(l, Ok(Some(_))) {
                        return;
                    },
                }
            }
        }
    }
}

/// Write one JSON line.
async fn write_line<T: serde::Serialize>(
    w: &mut tokio::net::unix::OwnedWriteHalf,
    msg: &T,
) -> std::io::Result<()> {
    let mut line = serde_json::to_string(msg)?;
    line.push('\n');
    w.write_all(line.as_bytes()).await
}
