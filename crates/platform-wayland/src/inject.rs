//! Injection through the `RemoteDesktop` portal + a libei sender.
//!
//! Once `ConnectToEIS` has handed out the libei socket, the portal's `Notify*` methods are never
//! called: the spec forbids mixing the two. A background task owns the libei connection (it must
//! keep answering pings) and applies inject/warp requests in order. It tracks the keys and
//! buttons it pressed, drops releases it never pressed, and releases everything held when the
//! [`PortalInject`] handle is dropped.

use std::{collections::HashSet, os::unix::net::UnixStream, time::Duration};

use anyhow::{Context as _, anyhow};
use ashpd::desktop::{
    CreateSessionOptions, PersistMode, Session,
    remote_desktop::{
        ConnectToEISOptions, DeviceType, RemoteDesktop, SelectDevicesOptions, StartOptions,
    },
};
use async_trait::async_trait;
use cc_core::{Axis, InputEvent, Point, Rect, platform::Inject};
use futures_util::StreamExt as _;
use reis::{
    ei,
    event::{Device, DeviceCapability, EiEvent},
    tokio::EiConvertEventStream,
};
use tokio::sync::{mpsc, oneshot};

use crate::{convert, token};

/// Name of the stored restore token.
const TOKEN: &str = "remote-desktop";
/// How long [`PortalInject::start`] waits for the compositor to resume pointer + keyboard.
const READY_TIMEOUT: Duration = Duration::from_secs(3);

/// A request to the task.
enum Cmd {
    /// [`Inject::inject`].
    Input(InputEvent),
    /// [`Inject::warp`].
    Warp(Point),
}

/// [`Inject`] handle; the work happens in the background task.
pub(crate) struct PortalInject {
    /// Requests to the task. Dropping it releases everything held and closes the session.
    cmds: mpsc::UnboundedSender<Cmd>,
}

impl PortalInject {
    /// Starts a `RemoteDesktop` session (permission dialog unless the restore token is
    /// accepted), connects to EIS and waits until the compositor resumes the devices. Must run
    /// inside a tokio runtime.
    pub(crate) async fn start() -> anyhow::Result<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        let (opened_tx, opened_rx) = oneshot::channel();
        let (ready_tx, ready_rx) = oneshot::channel();
        crate::spawn_backend("cc-inject", move || async move {
            match open().await {
                Ok((session, connection, ei)) => {
                    let _ = opened_tx.send(Ok(()));
                    let injector = Injector {
                        connection,
                        devices: Vec::new(),
                        sequence: 0,
                        keys: HashSet::new(),
                        buttons: HashSet::new(),
                        ready: Some(ready_tx),
                    };
                    injector.run(session, ei, rx).await;
                }
                Err(e) => {
                    let _ = opened_tx.send(Err(e));
                }
            }
        })?;
        // No timeout here: opening includes the permission dialog, which waits for a human.
        opened_rx
            .await
            .map_err(|_| anyhow!("input injection task ended"))??;
        match tokio::time::timeout(READY_TIMEOUT, ready_rx).await {
            Ok(Ok(r)) => r?,
            Ok(Err(_)) => return Err(anyhow!("EIS connection ended before devices were ready")),
            Err(_) => tracing::warn!("EIS pointer/keyboard not resumed after {READY_TIMEOUT:?}"),
        }
        Ok(Self { cmds: tx })
    }

    /// Queues `cmd` for the task.
    fn send(&self, cmd: Cmd) -> anyhow::Result<()> {
        self.cmds
            .send(cmd)
            .map_err(|_| anyhow!("input injection session ended"))
    }
}

/// Starts the `RemoteDesktop` session and the libei sender connection.
async fn open() -> anyhow::Result<(
    Session<RemoteDesktop>,
    reis::event::Connection,
    EiConvertEventStream,
)> {
    let bus = zbus::Connection::session()
        .await
        .context("D-Bus session bus")?;
    let portal = RemoteDesktop::with_connection(bus)
        .await
        .context("RemoteDesktop portal unavailable")?;
    let session = portal
        .create_session(CreateSessionOptions::default())
        .await
        .context("RemoteDesktop CreateSession")?;
    let stored = token::load(TOKEN);
    portal
        .select_devices(
            &session,
            SelectDevicesOptions::default()
                .set_devices(DeviceType::KEYBOARD | DeviceType::POINTER)
                .set_persist_mode(PersistMode::ExplicitlyRevoked)
                .set_restore_token(stored.as_deref()),
        )
        .await?
        .response()
        .context("RemoteDesktop SelectDevices")?;
    let selected = portal
        .start(&session, None, StartOptions::default())
        .await?
        .response()
        .context("RemoteDesktop Start (permission denied?)")?;
    if let Some(t) = selected.restore_token() {
        token::store(TOKEN, t);
    }
    let fd = portal
        .connect_to_eis(&session, ConnectToEISOptions::default())
        .await
        .context("RemoteDesktop ConnectToEIS")?;
    let stream = UnixStream::from(fd);
    stream.set_nonblocking(true)?;
    let context = ei::Context::new(stream)?;
    let (connection, ei) = context
        .handshake_tokio("common-cursor", ei::handshake::ContextType::Sender)
        .await
        .context("libei sender handshake")?;
    Ok((session, connection, ei))
}

#[async_trait]
impl Inject for PortalInject {
    async fn inject(&mut self, ev: InputEvent) -> anyhow::Result<()> {
        self.send(Cmd::Input(ev))
    }

    async fn warp(&mut self, to: Point) -> anyhow::Result<()> {
        self.send(Cmd::Warp(to))
    }
}

/// Records a press or release in `held`; `false` = a release that was never pressed (drop it).
fn track(held: &mut HashSet<u32>, code: u32, pressed: bool) -> bool {
    if pressed {
        held.insert(code);
        true
    } else {
        held.remove(&code)
    }
}

/// The task's state.
struct Injector {
    /// The libei connection (serial, flush).
    connection: reis::event::Connection,
    /// Devices the compositor resumed; we are emulating on each.
    devices: Vec<Device>,
    /// Next `start_emulating` sequence number.
    sequence: u32,
    /// evdev key codes pressed by us and not yet released.
    keys: HashSet<u32>,
    /// evdev button codes pressed by us and not yet released.
    buttons: HashSet<u32>,
    /// Fired once a pointer and a keyboard are resumed.
    ready: Option<oneshot::Sender<anyhow::Result<()>>>,
}

impl Injector {
    /// Applies requests and libei events until the handle is dropped or EIS goes away.
    async fn run(
        mut self,
        session: Session<RemoteDesktop>,
        mut ei: EiConvertEventStream,
        mut cmds: mpsc::UnboundedReceiver<Cmd>,
    ) {
        loop {
            tokio::select! {
                cmd = cmds.recv() => match cmd {
                    None => {
                        self.release_all();
                        break;
                    }
                    Some(Cmd::Input(ev)) => self.input(ev),
                    Some(Cmd::Warp(to)) => self.warp(to),
                },
                ev = ei.next() => match ev {
                    None => {
                        tracing::warn!("EIS connection closed; injection stopped");
                        break;
                    }
                    Some(Err(e)) => {
                        tracing::warn!("libei: {e}; injection stopped");
                        break;
                    }
                    Some(Ok(ev)) => {
                        if !self.on_ei(ev) {
                            break;
                        }
                    }
                },
            }
            if let Err(e) = self.connection.flush() {
                tracing::warn!("libei flush: {e}; injection stopped");
                break;
            }
        }
        if let Err(e) = session.close().await {
            tracing::debug!("closing RemoteDesktop session: {e}");
        }
    }

    /// Handles one libei event; `false` = the connection is over.
    fn on_ei(&mut self, ev: EiEvent) -> bool {
        match ev {
            EiEvent::SeatAdded(s) => s.seat.bind_capabilities(
                DeviceCapability::Pointer
                    | DeviceCapability::PointerAbsolute
                    | DeviceCapability::Keyboard
                    | DeviceCapability::Scroll
                    | DeviceCapability::Button,
            ),
            EiEvent::DeviceResumed(d) => {
                d.device
                    .device()
                    .start_emulating(self.connection.serial(), self.sequence);
                self.sequence = self.sequence.wrapping_add(1);
                self.devices.retain(|x| *x != d.device);
                self.devices.push(d.device);
                let has = |c| self.devices.iter().any(|d| d.has_capability(c));
                if has(DeviceCapability::Pointer)
                    && has(DeviceCapability::Keyboard)
                    && let Some(ready) = self.ready.take()
                {
                    let _ = ready.send(Ok(()));
                }
            }
            EiEvent::DevicePaused(d) => self.devices.retain(|x| *x != d.device),
            EiEvent::DeviceRemoved(d) => self.devices.retain(|x| *x != d.device),
            EiEvent::Disconnected(d) => {
                tracing::warn!(
                    "EIS disconnected: {:?} {}",
                    d.reason,
                    d.explanation.unwrap_or_default()
                );
                return false;
            }
            _ => {}
        }
        true
    }

    /// The first resumed device with `cap`, logging when there is none.
    fn device(&self, cap: DeviceCapability) -> Option<&Device> {
        let d = self.devices.iter().find(|d| d.has_capability(cap));
        if d.is_none() {
            tracing::debug!("no resumed EIS device with {cap:?}; event dropped");
        }
        d
    }

    /// Ends a logical frame on `device`.
    fn frame(&self, device: &Device) {
        device.device().frame(self.connection.serial(), now_us());
    }

    /// Injects one event.
    #[allow(clippy::cast_possible_truncation)] // libei takes f32 px; precision is plenty
    fn input(&mut self, ev: InputEvent) {
        match ev {
            InputEvent::Motion { dx, dy } => {
                if let Some(d) = self.device(DeviceCapability::Pointer)
                    && let Some(p) = d.interface::<ei::Pointer>()
                {
                    p.motion_relative(dx as f32, dy as f32);
                    self.frame(d);
                }
            }
            InputEvent::Button { button, pressed } => {
                let code = convert::button_to_evdev(button);
                if track(&mut self.buttons, code, pressed) {
                    self.button(code, pressed);
                }
            }
            InputEvent::Scroll { axis, value120 } => {
                if let Some(d) = self.device(DeviceCapability::Scroll)
                    && let Some(s) = d.interface::<ei::Scroll>()
                {
                    match axis {
                        Axis::Horizontal => s.scroll_discrete(value120, 0),
                        Axis::Vertical => s.scroll_discrete(0, value120),
                    }
                    self.frame(d);
                }
            }
            InputEvent::Key { code, pressed } => {
                if track(&mut self.keys, code, pressed) {
                    self.key(code, pressed);
                }
            }
        }
    }

    /// Sends a button event (no held tracking).
    fn button(&self, code: u32, pressed: bool) {
        if let Some(d) = self.device(DeviceCapability::Button)
            && let Some(b) = d.interface::<ei::Button>()
        {
            let state = if pressed {
                ei::button::ButtonState::Press
            } else {
                ei::button::ButtonState::Released
            };
            b.button(code, state);
            self.frame(d);
        }
    }

    /// Sends a key event (no held tracking).
    fn key(&self, code: u32, pressed: bool) {
        if let Some(d) = self.device(DeviceCapability::Keyboard)
            && let Some(k) = d.interface::<ei::Keyboard>()
        {
            let state = if pressed {
                ei::keyboard::KeyState::Press
            } else {
                ei::keyboard::KeyState::Released
            };
            k.key(code, state);
            self.frame(d);
        }
    }

    /// Moves the real cursor to `to` with the absolute pointer.
    #[allow(clippy::cast_possible_truncation)] // libei takes f32 px; precision is plenty
    fn warp(&self, to: Point) {
        let Some(d) = self.device(DeviceCapability::PointerAbsolute) else {
            tracing::warn!("no absolute pointer device; cannot warp to {to:?}");
            return;
        };
        let Some(p) = d.interface::<ei::PointerAbsolute>() else {
            return;
        };
        let regions: Vec<Rect> = d
            .regions()
            .iter()
            .map(|r| Rect::new(r.x.into(), r.y.into(), r.width.into(), r.height.into()))
            .collect();
        let Some(at) = convert::warp_target(&regions, to) else {
            tracing::warn!("absolute pointer has no regions; cannot warp to {to:?}");
            return;
        };
        p.motion_absolute(at.x as f32, at.y as f32);
        self.frame(d);
    }

    /// Releases every key and button we hold.
    fn release_all(&mut self) {
        for code in std::mem::take(&mut self.keys) {
            self.key(code, false);
        }
        for code in std::mem::take(&mut self.buttons) {
            self.button(code, false);
        }
    }
}

/// `CLOCK_MONOTONIC` in microseconds, the libei frame timestamp.
fn now_us() -> u64 {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    u64::try_from(t.tv_sec).unwrap_or(0) * 1_000_000 + u64::try_from(t.tv_nsec).unwrap_or(0) / 1000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_without_press_is_dropped() {
        let mut held = HashSet::new();
        assert!(!track(&mut held, 30, false));
        assert!(track(&mut held, 30, true));
        assert!(track(&mut held, 30, false));
        assert!(!track(&mut held, 30, false));
        assert_eq!(held, HashSet::new());
    }
}
