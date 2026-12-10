//! The daemon actor: one task owns all state and handles every input in order, so floor
//! control, capture and session changes never race each other.
//!
//! Inputs arrive as [`Msg`]s (IPC requests, coordinator messages, peer links, timers) or as
//! capture events. Network links run on their own tasks ([`attach`]) and only exchange
//! messages with the actor; each link carries a generation number so messages from a link
//! that was already replaced are ignored.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::sync::Arc;

use cc_core::floor::Floor;
use cc_core::layout::{Barrier, Layout};
use cc_core::platform::{Capture, CaptureEvent, Inject, Platform};
use cc_core::session::Member;
use cc_core::{DeviceId, Ghost, Point, Rect};
use cc_ipc::{Event, PeerPath, PermissionLevel, RequestBody, ResponseBody};
use cc_net::coordinator::{CoordSlot, Coordinator};
use cc_net::discovery::Lan;
use cc_net::link::{self, Link};
use cc_net::wire::{FromCoord, Hello, ToCoord, ToReceiver, ToSender};
use cc_net::{Endpoint, EndpointAddr};
use tokio::sync::{broadcast, mpsc, oneshot};
use tracing::{info, warn};

use crate::config::Config;

/// Everything the actor reacts to, besides capture events.
pub(crate) enum Msg {
    /// An IPC request and where to send the answer.
    Request(RequestBody, oneshot::Sender<ResponseBody>),
    /// From the coordinator link with this generation; `None` = link closed.
    Coord(u64, Option<FromCoord>),
    /// A new incoming input link (a sender dialed us).
    InConnected(Link<ToReceiver, ToSender>),
    /// From an incoming input link; `None` = closed.
    In(DeviceId, u64, Option<ToReceiver>),
    /// From an outgoing input link; `None` = closed or failed to connect.
    Out(DeviceId, u64, Option<ToSender>),
    /// A control request was not answered in time.
    ControlTimeout(u64),
    /// The network path to a peer changed.
    Path(PeerPath),
    /// The capture backend finished starting (`None` = unavailable). It starts in the
    /// background because the portal waits for the user to answer a permission dialog.
    CaptureReady(Option<Box<dyn Capture>>),
    /// The inject backend finished starting (`None` = unavailable); see [`Injector`].
    InjectReady(Option<Box<dyn Inject>>),
    /// Release everything and stop.
    Shutdown(oneshot::Sender<()>),
}

/// Sending side of a link owned by the actor.
pub(crate) struct LinkTx<T> {
    /// Generation; messages of other generations are stale.
    pub(crate) generation: u64,
    /// Messages to the peer; dropping it closes the link.
    pub(crate) tx: mpsc::UnboundedSender<T>,
}

/// The receiver-side injector. It is created on the first entry, in the background: the portal
/// may wait for the user to answer a dialog, and the actor must not stop meanwhile.
pub(crate) enum Injector {
    /// Not asked for yet.
    Idle,
    /// Being created; floor actions (`Inject`, `Warp`) queue up here, in order.
    Starting(Vec<cc_core::floor::Action>),
    /// Ready.
    Ready(Box<dyn Inject>),
    /// Creation failed or no platform: input is dropped.
    Failed,
}

/// A sender present on (or dialing into) this device.
pub(crate) struct InPeer {
    /// Its link.
    pub(crate) link: LinkTx<ToSender>,
    /// Its display name.
    pub(crate) name: String,
    /// Its cursor color.
    pub(crate) color: [u8; 3],
    /// An `allow-once` answer covers this connection.
    pub(crate) allowed_once: bool,
}

/// A control request waiting for a client's answer.
pub(crate) struct ControlPending {
    /// The sender.
    pub(crate) device: DeviceId,
    /// Where it entered.
    pub(crate) at: Point,
}

/// The session this daemon is in (or joining).
pub(crate) struct Session {
    /// Session id.
    pub(crate) id: cc_core::session::SessionId,
    /// Session name.
    pub(crate) name: String,
    /// Welcomed by the coordinator (not just pending).
    pub(crate) joined: bool,
    /// Members.
    pub(crate) members: Vec<Member>,
    /// Canvas.
    pub(crate) layout: Layout,
    /// Member addresses from the coordinator.
    pub(crate) addrs: HashMap<DeviceId, EndpointAddr>,
    /// Link to the coordinator.
    pub(crate) coord: LinkTx<ToCoord>,
    /// The `Join` request waiting for the coordinator's first answer.
    pub(crate) join_reply: Option<oneshot::Sender<ResponseBody>>,
    /// Where to redial the coordinator if the link drops (`None` when hosting).
    pub(crate) rejoin_addr: Option<EndpointAddr>,
    /// Dropping this cancels a pending rejoin loop.
    pub(crate) rejoin_guard: Option<oneshot::Sender<()>>,
    /// We own the session (from `Welcome`).
    pub(crate) owner: bool,
    /// Layout preset names.
    pub(crate) presets: Vec<String>,
    /// Join requests the coordinator sent us as an owner (sessions we do not host).
    pub(crate) requests: Vec<cc_core::session::JoinRequest>,
    /// An `Invite` request waiting for the coordinator's ticket.
    pub(crate) invite_reply: Option<oneshot::Sender<ResponseBody>>,
}

/// All daemon state.
pub(crate) struct Daemon {
    /// This device.
    pub(crate) me: DeviceId,
    /// Our hello (name, color).
    pub(crate) hello: Hello,
    /// Configuration.
    pub(crate) config: Config,
    /// The iroh endpoint.
    pub(crate) ep: Endpoint,
    /// LAN discovery, if enabled.
    pub(crate) lan: Option<Lan>,
    /// Where the coordinator protocol handler finds the hosted coordinator.
    pub(crate) coord_slot: CoordSlot,
    /// The hosted coordinator.
    pub(crate) hosting: Option<Arc<Coordinator>>,
    /// Sender into our own inbox (for spawned tasks).
    pub(crate) tx: mpsc::UnboundedSender<Msg>,
    /// Events to IPC subscribers.
    pub(crate) events: broadcast::Sender<Event>,
    /// The OS backend.
    pub(crate) platform: Option<Arc<dyn Platform>>,
    /// Capture backend (sender side).
    pub(crate) capture: Option<Box<dyn Capture>>,
    /// Inject backend (receiver side), created on the first entry.
    pub(crate) injector: Injector,
    /// Our monitors.
    pub(crate) monitors: Vec<Rect>,
    /// Ghost lists to the overlay.
    pub(crate) overlay: Option<std::sync::mpsc::Sender<Vec<Ghost>>>,
    /// Current session.
    pub(crate) session: Option<Session>,
    /// Next link generation.
    pub(crate) next_gen: u64,
    /// Receiver-side floor control.
    pub(crate) floor: Floor,
    /// Senders connected to us.
    pub(crate) incoming: HashMap<DeviceId, InPeer>,
    /// Who drives our cursor.
    pub(crate) floor_owner: Option<DeviceId>,
    /// Control permission per remote device.
    pub(crate) permissions: BTreeMap<DeviceId, PermissionLevel>,
    /// Local lock: deny all control.
    pub(crate) locked: bool,
    /// Unanswered control requests.
    pub(crate) control: HashMap<u64, ControlPending>,
    /// Next control request id.
    pub(crate) next_control: u64,
    /// Our links to receivers.
    pub(crate) outgoing: HashMap<DeviceId, LinkTx<ToReceiver>>,
    /// Where captured input goes now.
    pub(crate) target: Option<DeviceId>,
    /// Emergency chord keys currently held during capture.
    pub(crate) chord: BTreeSet<u32>,
    /// Barriers last given to the capture backend.
    pub(crate) armed: Option<Vec<Barrier>>,
    /// Network paths to peers.
    pub(crate) paths: BTreeMap<DeviceId, PeerPath>,
}

impl std::fmt::Debug for Msg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Msg")
    }
}

/// An error response.
pub(crate) fn error(message: impl Into<String>) -> ResponseBody {
    ResponseBody::Error {
        message: message.into(),
    }
}

/// One step of the actor loop.
enum Step {
    /// A message (`None` = every handle is gone).
    Msg(Option<Msg>),
    /// A capture event.
    Capture(anyhow::Result<CaptureEvent>),
}

impl Daemon {
    /// The actor loop.
    pub(crate) async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Msg>) {
        loop {
            let step = {
                let capture = self.capture.as_mut();
                tokio::select! {
                    m = rx.recv() => Step::Msg(m),
                    ev = next_capture(capture) => Step::Capture(ev),
                }
            };
            match step {
                Step::Msg(None) => break,
                Step::Msg(Some(Msg::Shutdown(done))) => {
                    self.shutdown().await;
                    let _ = done.send(());
                    break;
                }
                Step::Msg(Some(m)) => self.handle(m).await,
                Step::Capture(ev) => self.on_capture(ev).await,
            }
        }
    }

    /// Dispatch one message.
    async fn handle(&mut self, m: Msg) {
        match m {
            Msg::Request(body, reply) => self.on_request(body, reply).await,
            Msg::Coord(generation, msg) => self.on_coord(generation, msg).await,
            Msg::InConnected(link) => self.on_in_connected(link).await,
            Msg::In(peer, generation, msg) => self.on_in(peer, generation, msg).await,
            Msg::Out(peer, generation, msg) => self.on_out(peer, generation, msg).await,
            Msg::ControlTimeout(id) => self.on_control_timeout(id),
            Msg::Path(p) => {
                self.paths.insert(p.peer, p.clone());
                self.emit(Event::PathChanged(p));
            }
            Msg::InjectReady(inject) => self.on_inject_ready(inject).await,
            Msg::CaptureReady(capture) => {
                if capture.is_some() {
                    info!("input capture ready");
                }
                self.capture = capture;
                self.armed = None;
                self.rearm().await;
            }
            // Handled by `run`.
            Msg::Shutdown(_) => {}
        }
    }

    /// Answer an IPC request (some are answered later, e.g. `Join`).
    async fn on_request(&mut self, body: RequestBody, reply: oneshot::Sender<ResponseBody>) {
        let resp = match body {
            RequestBody::Status => ResponseBody::Status(Box::new(self.status())),
            RequestBody::Host { name, policy } => self.host(name, &policy),
            RequestBody::StopHosting => self.stop_hosting().await,
            RequestBody::Sessions => self.lan_sessions(),
            RequestBody::Join { target, password } => {
                return self.join(target, password, reply);
            }
            RequestBody::CreateOnServer {
                server,
                name,
                policy,
            } => return self.create_on_server(&server, name, policy, reply),
            RequestBody::LeaveSession => self.leave_session().await,
            RequestBody::Invite => return self.invite(reply),
            RequestBody::JoinRequests => self.join_requests(),
            RequestBody::ApproveJoin { id } => self.decide_join(id, true),
            RequestBody::DenyJoin { id } => self.decide_join(id, false),
            RequestBody::SavePreset { name } => self.preset(ToCoord::SavePreset { name }),
            RequestBody::ApplyPreset { name } => self.preset(ToCoord::ApplyPreset { name }),
            RequestBody::DeletePreset { name } => self.preset(ToCoord::DeletePreset { name }),
            RequestBody::MoveDevice { device, origin } => self.move_device(device, origin),
            RequestBody::SetPermission { device, level } => {
                self.set_permission(device, level).await
            }
            RequestBody::AnswerControl { request, answer } => {
                self.answer_control(request, answer).await
            }
            RequestBody::Lock { locked } => self.lock(locked).await,
            RequestBody::Subscribe => error("subscribe through the IPC socket"),
        };
        let _ = reply.send(resp);
    }

    /// Push an event to subscribers.
    pub(crate) fn emit(&self, ev: Event) {
        let _ = self.events.send(ev);
    }

    /// A fresh link generation.
    pub(crate) fn generation(&mut self) -> u64 {
        self.next_gen += 1;
        self.next_gen
    }

    /// Arm the barriers this device should have: those of the layout while in a session and
    /// nobody drives our cursor (injected motion must not hit our own barriers), else none.
    pub(crate) async fn rearm(&mut self) {
        let want = match &self.session {
            Some(s) if s.joined && !self.floor.has_owner() => s.layout.barriers(self.me),
            _ => Vec::new(),
        };
        if self.armed.as_ref() == Some(&want) {
            return;
        }
        if let Some(c) = self.capture.as_mut() {
            if let Err(e) = c.set_barriers(&want).await {
                warn!("arming barriers: {e:#}");
                return;
            }
            self.armed = Some(want);
        }
    }

    /// Release everything held and leave: used on SIGINT/SIGTERM.
    async fn shutdown(&mut self) {
        info!("shutting down");
        if self.hosting.is_some() {
            self.stop_hosting().await;
        } else {
            self.leave_session().await;
        }
        // Dropping the injector releases everything it still holds.
        self.injector = Injector::Idle;
    }
}

/// The next capture event, or never without capture.
async fn next_capture(capture: Option<&mut Box<dyn Capture>>) -> anyhow::Result<CaptureEvent> {
    match capture {
        Some(c) => c.next().await,
        None => std::future::pending().await,
    }
}

/// Run a link on its own task: wait for `connect`, then forward its messages into the
/// actor (wrapped by `wrap`, with `wrap(None)` when it ends) and messages from the returned
/// sender to the peer. Messages sent before the link is up are buffered. Dropping the returned
/// sender closes the link.
pub(crate) fn attach<In, Out, F, W>(
    actor: &mpsc::UnboundedSender<Msg>,
    connect: F,
    wrap: W,
) -> mpsc::UnboundedSender<Out>
where
    In: Send + 'static,
    Out: Send + 'static,
    F: Future<Output = anyhow::Result<Link<In, Out>>> + Send + 'static,
    W: Fn(Option<In>) -> Msg + Send + 'static,
{
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Out>();
    let actor = actor.clone();
    tokio::spawn(async move {
        let mut link = match connect.await {
            Ok(link) => link,
            Err(e) => {
                warn!("link failed: {e:#}");
                let _ = actor.send(wrap(None));
                return;
            }
        };
        if let Some(conn) = &link.conn {
            let peer = link.peer;
            let paths = actor.clone();
            link::watch_paths(conn, move |relay, rtt| {
                let _ = paths.send(Msg::Path(PeerPath {
                    peer,
                    relay,
                    rtt_ms: rtt.map(|d| d.as_secs_f64() * 1000.0),
                }));
            });
        }
        loop {
            tokio::select! {
                m = link.rx.recv() => match m {
                    Some(m) => {
                        if actor.send(wrap(Some(m))).is_err() {
                            return;
                        }
                    }
                    None => break,
                },
                o = out_rx.recv() => match o {
                    Some(o) => {
                        if link.tx.send(o).is_err() {
                            break;
                        }
                    }
                    None => return,
                },
            }
        }
        let _ = actor.send(wrap(None));
    });
    out_tx
}
