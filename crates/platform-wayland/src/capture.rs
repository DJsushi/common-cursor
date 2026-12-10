//! Capture through the `InputCapture` portal + a libei receiver.
//!
//! One background task owns the portal session and the libei stream, so the portal's signals,
//! libei events and the daemon's commands are handled in one place, in order. The task also
//! recreates the session (with backoff) when the compositor ends it: `KWin` does that on monitor
//! layout changes (lan-mouse #512), and staying silently dead would leave the user without
//! barriers.
//!
//! Barrier ids reported by the portal are never used: `KWin` 6.7 sends its own ids or none. The
//! `Activated` signal's cursor position is the only thing the daemon gets.

use std::{num::NonZeroU32, os::unix::net::UnixStream, time::Duration};

use anyhow::{Context as _, anyhow};
use ashpd::desktop::{
    PersistMode, Session,
    input_capture::{
        Barrier as PortalBarrier, Capabilities, ConnectToEISOptions, CreateSession2Options,
        CreateSessionOptions, DisableOptions, EnableOptions, GetZonesOptions, InputCapture,
        ReleaseOptions, SetPointerBarriersOptions, StartOptions,
    },
};
use async_trait::async_trait;
use cc_core::{
    InputEvent, Point, Rect,
    layout::Barrier,
    platform::{Capture, CaptureEvent},
};
use futures_util::StreamExt as _;
use reis::{
    ei,
    event::{DeviceCapability, EiEvent},
    tokio::EiConvertEventStream,
};
use tokio::{
    sync::{mpsc, oneshot},
    time::Instant,
};

use crate::{convert, token};

/// Name of the stored restore token.
const TOKEN: &str = "input-capture";
/// First delay before recreating a dead session; doubles up to [`MAX_BACKOFF`].
const MIN_BACKOFF: Duration = Duration::from_secs(1);
/// Longest delay between attempts to recreate a session.
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// A session that lived this long resets the backoff.
const HEALTHY: Duration = Duration::from_secs(30);

/// A request from [`PortalCapture`] to the task, with its reply channel.
enum Cmd {
    /// [`Capture::set_barriers`].
    SetBarriers(Vec<Barrier>, oneshot::Sender<anyhow::Result<()>>),
    /// [`Capture::release`].
    Release(Option<Point>, oneshot::Sender<anyhow::Result<()>>),
}

/// [`Capture`] handle; the work happens in the background task.
pub(crate) struct PortalCapture {
    /// Commands to the task. Dropping it ends the task and closes the portal session.
    cmds: mpsc::UnboundedSender<Cmd>,
    /// Events from the task.
    events: mpsc::UnboundedReceiver<CaptureEvent>,
}

impl PortalCapture {
    /// Opens the first portal session (shows the permission dialog unless a restore token is
    /// accepted) and starts the background task. Must run inside a tokio runtime.
    pub(crate) async fn start() -> anyhow::Result<Self> {
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let (open_tx, open_rx) = oneshot::channel();
        crate::spawn_backend("cc-capture", move || async move {
            match Live::open().await {
                Ok(live) => {
                    let _ = open_tx.send(Ok(()));
                    run(live, cmd_rx, ev_tx).await;
                }
                Err(e) => {
                    let _ = open_tx.send(Err(e));
                }
            }
        })?;
        open_rx.await.map_err(|_| ended())??;
        Ok(Self {
            cmds: cmd_tx,
            events: ev_rx,
        })
    }

    /// Sends `cmd` built around a reply channel and waits for the reply.
    async fn call(
        &self,
        cmd: impl FnOnce(oneshot::Sender<anyhow::Result<()>>) -> Cmd,
    ) -> anyhow::Result<()> {
        let (tx, rx) = oneshot::channel();
        self.cmds.send(cmd(tx)).map_err(|_| ended())?;
        rx.await.map_err(|_| ended())?
    }
}

/// Error for a capture task that is gone.
fn ended() -> anyhow::Error {
    anyhow!("input capture task ended")
}

#[async_trait]
impl Capture for PortalCapture {
    async fn set_barriers(&mut self, barriers: &[Barrier]) -> anyhow::Result<()> {
        let barriers = barriers.to_vec();
        self.call(|tx| Cmd::SetBarriers(barriers, tx)).await
    }

    async fn next(&mut self) -> anyhow::Result<CaptureEvent> {
        self.events.recv().await.ok_or_else(ended)
    }

    async fn release(&mut self, at: Option<Point>) -> anyhow::Result<()> {
        self.call(|tx| Cmd::Release(at, tx)).await
    }
}

/// A running portal session and its libei receiver.
struct Live {
    /// The portal proxy.
    portal: InputCapture,
    /// The capture session.
    session: Session<InputCapture>,
    /// Flushes requests (capability binding) to the EIS server.
    connection: reis::event::Connection,
}

impl Live {
    /// Creates and starts a session, connects to EIS and does the libei handshake. Also returns
    /// the captured input stream (kept apart so it can be polled while `self` is borrowed).
    async fn open() -> anyhow::Result<(Self, EiConvertEventStream)> {
        let bus = zbus::Connection::session()
            .await
            .context("D-Bus session bus")?;
        let portal = InputCapture::with_connection(bus)
            .await
            .context("InputCapture portal unavailable (needs Plasma >= 6.1 or GNOME >= 45)")?;
        let session = create_session(&portal).await?;
        let fd = portal
            .connect_to_eis(&session, ConnectToEISOptions::default())
            .await
            .context("InputCapture ConnectToEIS")?;
        let stream = UnixStream::from(fd);
        stream.set_nonblocking(true)?;
        let context = ei::Context::new(stream)?;
        let (connection, ei) = context
            .handshake_tokio("common-cursor", ei::handshake::ContextType::Receiver)
            .await
            .context("libei receiver handshake")?;
        Ok((
            Self {
                portal,
                session,
                connection,
            },
            ei,
        ))
    }

    /// Re-reads the zones and replaces the portal barriers with `barriers`; empty disarms.
    async fn arm(&self, barriers: &[Barrier]) -> anyhow::Result<()> {
        // GNOME refuses barrier changes on an enabled session; on KWin this is harmless.
        if let Err(e) = self
            .portal
            .disable(&self.session, DisableOptions::default())
            .await
        {
            tracing::debug!("InputCapture Disable: {e}");
        }
        if barriers.is_empty() {
            return Ok(());
        }
        let zones = self
            .portal
            .zones(&self.session, GetZonesOptions::default())
            .await?
            .response()
            .context("InputCapture GetZones")?;
        let rects: Vec<Rect> = zones
            .regions()
            .iter()
            .map(|r| {
                Rect::new(
                    r.x_offset().into(),
                    r.y_offset().into(),
                    r.width().into(),
                    r.height().into(),
                )
            })
            .collect();
        let portal_barriers: Vec<PortalBarrier> = convert::portal_barriers(barriers, &rects)
            .into_iter()
            .zip(1..)
            .filter_map(|(pos, id)| Some(PortalBarrier::new(NonZeroU32::new(id)?, pos)))
            .collect();
        if portal_barriers.is_empty() {
            tracing::warn!("no barrier lies on an edge of the portal zones {rects:?}");
            return Ok(());
        }
        let resp = self
            .portal
            .set_pointer_barriers(
                &self.session,
                &portal_barriers,
                zones.zone_set(),
                SetPointerBarriersOptions::default(),
            )
            .await?
            .response()
            .context("InputCapture SetPointerBarriers")?;
        if !resp.failed_barriers().is_empty() {
            tracing::warn!(
                "the compositor rejected barriers {:?} of {portal_barriers:?}",
                resp.failed_barriers()
            );
        }
        self.portal
            .enable(&self.session, EnableOptions::default())
            .await
            .context("InputCapture Enable")?;
        tracing::debug!("armed {} portal barriers", portal_barriers.len());
        Ok(())
    }
}

/// Creates a session with the v2 API (restore token, persistent permission) when the portal has
/// it, else with v1 (permission dialog on every start).
async fn create_session(portal: &InputCapture) -> anyhow::Result<Session<InputCapture>> {
    let caps = Capabilities::KEYBOARD | Capabilities::POINTER;
    match portal
        .create_session2(CreateSession2Options::default())
        .await
    {
        Ok(session) => {
            let opts = StartOptions::default()
                .set_capabilities(caps)
                .set_restore_token(token::load(TOKEN))
                .set_persist_mode(PersistMode::ExplicitlyRevoked);
            let resp = portal
                .start(&session, None, opts)
                .await?
                .response()
                .context("InputCapture Start (permission denied?)")?;
            if let Some(t) = resp.restore_token() {
                token::store(TOKEN, t);
            }
            Ok(session)
        }
        Err(ashpd::Error::RequiresVersion(..)) => {
            tracing::info!("InputCapture portal v1: no restore token, dialog on every start");
            let (session, _) = portal
                .create_session(None, CreateSessionOptions::default().set_capabilities(caps))
                .await
                .context("InputCapture CreateSession")?;
            Ok(session)
        }
        Err(e) => Err(e).context("InputCapture CreateSession2"),
    }
}

/// State that survives session recreation.
#[derive(Default)]
struct State {
    /// The barriers the daemon wants armed.
    barriers: Vec<Barrier>,
    /// Input is currently captured.
    active: bool,
    /// The portal's id for the current activation, if it sent one.
    activation_id: Option<u32>,
    /// Barriers changed while active; re-arm once the capture ends.
    rearm: bool,
}

/// Why [`serve`] returned.
enum End {
    /// The [`PortalCapture`] handle was dropped.
    Shutdown,
    /// The session died; recreate it.
    Died(anyhow::Error),
}

/// The background task: serves sessions and recreates them when they die.
async fn run(
    live: (Live, EiConvertEventStream),
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
    events: mpsc::UnboundedSender<CaptureEvent>,
) {
    let mut st = State::default();
    let mut live = Some(live);
    let mut backoff = MIN_BACKOFF;
    loop {
        let (session, mut ei) = match live.take() {
            Some(l) => l,
            None => match Live::open().await {
                Ok(l) => {
                    tracing::info!("input capture session recreated");
                    l
                }
                Err(e) => {
                    tracing::warn!("recreating input capture session: {e:#}; retry in {backoff:?}");
                    if !wait(backoff, &mut cmds, &mut st).await {
                        return;
                    }
                    backoff = (backoff * 2).min(MAX_BACKOFF);
                    continue;
                }
            },
        };
        let started = Instant::now();
        let end = serve(&session, &mut ei, &mut st, &mut cmds, &events).await;
        if let Err(e) = session.session.close().await {
            tracing::debug!("closing input capture session: {e}");
        }
        if std::mem::take(&mut st.active) {
            let _ = events.send(CaptureEvent::Deactivated);
        }
        match end {
            End::Shutdown => return,
            End::Died(e) => {
                if started.elapsed() >= HEALTHY {
                    backoff = MIN_BACKOFF;
                }
                tracing::warn!("input capture session ended: {e:#}; recreating in {backoff:?}");
                if !wait(backoff, &mut cmds, &mut st).await {
                    return;
                }
                backoff = (backoff * 2).min(MAX_BACKOFF);
            }
        }
    }
}

/// Sleeps `delay` while answering commands without a session. `false` = shut down.
async fn wait(delay: Duration, cmds: &mut mpsc::UnboundedReceiver<Cmd>, st: &mut State) -> bool {
    let sleep = tokio::time::sleep(delay);
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            () = &mut sleep => return true,
            cmd = cmds.recv() => match cmd {
                None => return false,
                // Stored; armed when the next session starts.
                Some(Cmd::SetBarriers(b, reply)) => {
                    st.barriers = b;
                    let _ = reply.send(Ok(()));
                }
                Some(Cmd::Release(_, reply)) => {
                    let _ = reply.send(Ok(()));
                }
            },
        }
    }
}

/// Handles one session until it dies or the handle is dropped.
#[allow(clippy::too_many_lines)] // one select! over every source; splitting it hides the flow
async fn serve(
    live: &Live,
    ei: &mut EiConvertEventStream,
    st: &mut State,
    cmds: &mut mpsc::UnboundedReceiver<Cmd>,
    events: &mpsc::UnboundedSender<CaptureEvent>,
) -> End {
    /// Unwraps a signal subscription or ends the session.
    macro_rules! signal {
        ($e:expr, $name:literal) => {
            match $e.await {
                Ok(s) => Box::pin(s),
                Err(e) => return End::Died(anyhow::Error::new(e).context($name)),
            }
        };
    }
    let mut activated = signal!(live.portal.receive_activated(), "Activated signal");
    let mut deactivated = signal!(live.portal.receive_deactivated(), "Deactivated signal");
    let mut zones_changed = signal!(live.portal.receive_zones_changed(), "ZonesChanged signal");
    let mut disabled = signal!(live.portal.receive_disabled(), "Disabled signal");
    let mut closed = signal!(live.session.receive_closed(), "Closed signal");

    if let Err(e) = live.arm(&st.barriers).await {
        return End::Died(e);
    }
    let mut scroll = convert::ScrollAccumulator::default();

    loop {
        tokio::select! {
            cmd = cmds.recv() => match cmd {
                None => return End::Shutdown,
                Some(Cmd::SetBarriers(b, reply)) => {
                    st.barriers = b;
                    let r = if st.active {
                        // Re-arming disables the session, which would end this capture.
                        st.rearm = true;
                        Ok(())
                    } else {
                        live.arm(&st.barriers).await
                    };
                    let _ = reply.send(r);
                }
                Some(Cmd::Release(at, reply)) => {
                    let mut r = Ok(());
                    if std::mem::take(&mut st.active) {
                        let opts = ReleaseOptions::default()
                            .set_activation_id(st.activation_id)
                            .set_cursor_position(at.map(|p| (p.x, p.y)));
                        r = live.portal.release(&live.session, opts).await
                            .context("InputCapture Release");
                    }
                    if r.is_ok() && std::mem::take(&mut st.rearm) {
                        r = live.arm(&st.barriers).await;
                    }
                    let _ = reply.send(r);
                }
            },
            Some(a) = activated.next() => {
                let Some((x, y)) = a.cursor_position() else {
                    // Without a position the daemon cannot find the target; give input back.
                    tracing::warn!("Activated without cursor_position; releasing");
                    let opts = ReleaseOptions::default().set_activation_id(a.activation_id());
                    if let Err(e) = live.portal.release(&live.session, opts).await {
                        tracing::warn!("InputCapture Release: {e}");
                    }
                    continue;
                };
                st.active = true;
                st.activation_id = a.activation_id();
                let at = Point::new(x.into(), y.into());
                tracing::debug!("capture activated at {at:?}");
                let _ = events.send(CaptureEvent::Activated { at });
            },
            Some(d) = deactivated.next() => {
                // A Deactivated for an older activation (e.g. one we released) is stale.
                let current = d.activation_id().is_none()
                    || st.activation_id.is_none()
                    || d.activation_id() == st.activation_id;
                if current && std::mem::take(&mut st.active) {
                    let _ = events.send(CaptureEvent::Deactivated);
                }
                if !st.active && std::mem::take(&mut st.rearm)
                    && let Err(e) = live.arm(&st.barriers).await
                {
                    return End::Died(e);
                }
            },
            Some(_) = zones_changed.next() => {
                tracing::info!("capture zones changed; re-arming barriers");
                if st.active {
                    st.rearm = true;
                } else if let Err(e) = live.arm(&st.barriers).await {
                    return End::Died(e);
                }
            },
            Some(_) = disabled.next() => {
                if std::mem::take(&mut st.active) {
                    let _ = events.send(CaptureEvent::Deactivated);
                }
                // Only Enable, not a full re-arm: our own Disable may emit this signal too.
                if !st.barriers.is_empty()
                    && let Err(e) = live.portal.enable(&live.session, EnableOptions::default()).await
                {
                    tracing::warn!("re-enabling input capture after Disabled: {e}");
                }
            },
            Some(_) = closed.next() => return End::Died(anyhow!("the portal closed the session")),
            ev = ei.next() => match ev {
                None => return End::Died(anyhow!("EIS connection closed")),
                Some(Err(e)) => return End::Died(anyhow::Error::new(e).context("libei")),
                Some(Ok(ev)) => {
                    if let Some(end) = on_ei(ev, live, &mut scroll, events) {
                        return end;
                    }
                }
            },
        }
    }
}

/// Handles one libei event; `Some` ends the session.
fn on_ei(
    ev: EiEvent,
    live: &Live,
    scroll: &mut convert::ScrollAccumulator,
    events: &mpsc::UnboundedSender<CaptureEvent>,
) -> Option<End> {
    let input = |ev| {
        let _ = events.send(CaptureEvent::Input(ev));
    };
    match ev {
        EiEvent::SeatAdded(s) => {
            s.seat.bind_capabilities(
                DeviceCapability::Pointer
                    | DeviceCapability::Keyboard
                    | DeviceCapability::Scroll
                    | DeviceCapability::Button,
            );
            if let Err(e) = live.connection.flush() {
                return Some(End::Died(anyhow!("libei flush: {e}")));
            }
        }
        EiEvent::Disconnected(d) => {
            return Some(End::Died(anyhow!(
                "EIS disconnected: {:?} {}",
                d.reason,
                d.explanation.unwrap_or_default()
            )));
        }
        EiEvent::PointerMotion(m) => input(InputEvent::Motion {
            dx: m.dx.into(),
            dy: m.dy.into(),
        }),
        EiEvent::Button(b) => input(InputEvent::Button {
            button: convert::button_from_evdev(b.button),
            pressed: b.state == ei::button::ButtonState::Press,
        }),
        EiEvent::KeyboardKey(k) => input(InputEvent::Key {
            code: k.key,
            pressed: k.state == ei::keyboard::KeyState::Press,
        }),
        EiEvent::ScrollDelta(s) => scroll.smooth(s.dx.into(), s.dy.into()),
        EiEvent::ScrollDiscrete(s) => scroll.discrete(s.discrete_dx, s.discrete_dy),
        EiEvent::Frame(_) => {
            for (axis, value120) in scroll.frame() {
                input(InputEvent::Scroll { axis, value120 });
            }
        }
        _ => {}
    }
    None
}
