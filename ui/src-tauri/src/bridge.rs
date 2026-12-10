//! The daemon bridge: request forwarding, the event pump and daemon auto-start.

use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use cc_core::layout::Layout;
use cc_core::{DeviceId, Point};
use cc_ipc::client::{Client, default_socket_path};
use cc_ipc::{Event, RequestBody, ResponseBody};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Mutex;

/// The connection used by [`request`]; reconnected lazily after an error.
#[derive(Default)]
pub(crate) struct Bridge {
    /// `None` until the first request or after a connection error.
    client: Mutex<Option<Client>>,
}

/// Serializes daemon auto-start so the pump and a request never spawn two daemons.
static SPAWN: Mutex<()> = Mutex::const_new(());

/// Send one request to the daemon (starting it if needed) and return its response.
#[tauri::command]
pub(crate) async fn request(
    bridge: State<'_, Bridge>,
    body: RequestBody,
) -> Result<ResponseBody, String> {
    let mut slot = bridge.client.lock().await;
    if slot.is_none() {
        *slot = Some(connect().await.map_err(|e| e.to_string())?);
    }
    let Some(client) = slot.as_mut() else {
        return Err("no connection".into());
    };
    let result = client.request(body).await;
    if result.is_err() {
        *slot = None;
    }
    result.map_err(|e| e.to_string())
}

/// Snap a dragged device's `origin` to its neighbours, so snapping lives only in `cc-core`.
// Tauri hands command arguments over by value.
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
pub(crate) fn snap(layout: Layout, device: DeviceId, origin: Point, radius: f64) -> Point {
    layout.snap(device, origin, radius)
}

/// Forward every daemon event to the frontend, reconnecting forever.
///
/// Emits `daemon-up` on each (re)connect so the frontend reloads its state, `daemon-down` when
/// the stream ends and `daemon-event` for each [`Event`].
pub(crate) async fn pump(app: AppHandle) {
    loop {
        if let Err(e) = stream(&app).await {
            eprintln!("common-cursor-ui: daemon stream: {e}");
        }
        let _ = app.emit("daemon-down", ());
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// One subscription, until the daemon closes the connection.
async fn stream(app: &AppHandle) -> io::Result<()> {
    let mut client = connect().await?;
    client.subscribe().await?;
    app.emit("daemon-up", ()).map_err(io::Error::other)?;
    while let Some(event) = client.next_event().await? {
        if let Event::StatusChanged(status) = &event {
            crate::tray::set_locked(&app.state::<crate::tray::Tray>(), status.locked);
        }
        app.emit("daemon-event", &event).map_err(io::Error::other)?;
    }
    Ok(())
}

/// Connect to the daemon socket; start `common-cursor daemon` and retry for ~5 s if it is down.
async fn connect() -> io::Result<Client> {
    let path = default_socket_path();
    let _guard = SPAWN.lock().await;
    if let Ok(c) = Client::connect(&path).await {
        return Ok(c);
    }
    spawn_daemon()?;
    let mut last = io::Error::other("daemon did not start");
    for _ in 0..25 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        match Client::connect(&path).await {
            Ok(c) => return Ok(c),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Start the daemon detached from this process: it outlives the UI.
fn spawn_daemon() -> io::Result<()> {
    // Prefer the binary next to this one (a Nix or cargo build), else `$PATH`.
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("common-cursor")))
        .filter(|p| Path::new(p).is_file());
    let mut cmd = Command::new(sibling.as_deref().unwrap_or(Path::new("common-cursor")));
    cmd.arg("daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd.spawn()?;
    // Reap it when it exits so no zombie stays behind.
    std::thread::spawn(move || child.wait());
    Ok(())
}
