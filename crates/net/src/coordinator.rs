//! The coordinator service: networking, broadcasting and persistence around
//! [`SessionState`] (PLAN.md §7, §16.3).
//!
//! Every member, the host's own daemon included, talks to the coordinator through a
//! [`Link`]: remote members over `common-cursor/coord/1`, the host in-process
//! ([`Coordinator::connect_local`]). The coordinator pushes members, layout and peer addresses
//! to every online member after each change, and persists the state after each change.
//!
//! The same type serves an embedded session (one per daemon) and every session of a
//! `common-cursor-server`. Owners (the creator, and an embedded coordinator's host) approve
//! joins and create invites; any member edits the layout and its presets.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use anyhow::Context;
use cc_core::DeviceId;
use cc_core::session::{
    DEFAULT_TICKET_TTL, JoinOutcome, JoinRequest, RejectReason, SessionId, SessionState,
};
use iroh::endpoint::{Connection, VarInt};
use iroh::protocol::{AcceptError, ProtocolHandler};
use iroh::{Endpoint, EndpointAddr};
use tokio::sync::mpsc;
use tracing::{info, warn};

use crate::link::{self, Link};
use crate::ticket::InviteTicket;
use crate::wire::{FromCoord, Hello, ToCoord};

/// The open link of a member (or a device waiting for approval).
#[derive(Debug)]
struct Conn {
    /// Distinguishes a reconnect from the connection it replaces.
    id: u64,
    /// Messages to the member.
    tx: mpsc::UnboundedSender<FromCoord>,
}

/// A join request as received on a link.
struct JoinMsg<'a> {
    /// The device.
    peer: DeviceId,
    /// Its hello (name, color).
    hello: &'a Hello,
    /// Its last reported monitors.
    monitors: Vec<cc_core::Rect>,
    /// The session it asks for.
    session: SessionId,
    /// Its credentials.
    auth: cc_core::session::JoinAuth,
    /// Its address.
    addr: EndpointAddr,
}

/// Mutable coordinator state.
#[derive(Debug)]
struct Inner {
    /// The session.
    state: SessionState,
    /// The embedded host: always an owner (session files from before M3 have none).
    host: Option<DeviceId>,
    /// Online members.
    links: HashMap<DeviceId, Conn>,
    /// Devices waiting for the host's approval.
    waiting: HashMap<DeviceId, Conn>,
    /// Last known address of every device that sent a join.
    addrs: HashMap<DeviceId, EndpointAddr>,
    /// Next [`Conn::id`].
    next_conn: u64,
    /// Stopped: no new links are served.
    closed: bool,
}

/// One hosted session.
#[derive(Debug)]
pub struct Coordinator {
    /// State behind a lock held only for short, non-async sections.
    inner: Mutex<Inner>,
    /// Where the session is persisted (`None` = not persisted).
    persist: Option<PathBuf>,
    /// Hello sent to members (the host's name and color).
    hello: Hello,
    /// The endpoint invite tickets point to (`None` = no invites).
    ep: Option<Endpoint>,
}

impl Coordinator {
    /// A coordinator for `state`, persisted to `persist` after every change. Invites point to
    /// `ep`. `host` is the embedded host's device, an owner whatever the state says.
    #[must_use]
    pub fn new(
        state: SessionState,
        persist: Option<PathBuf>,
        hello: Hello,
        ep: Option<Endpoint>,
        host: Option<DeviceId>,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                state,
                host,
                links: HashMap::new(),
                waiting: HashMap::new(),
                addrs: HashMap::new(),
                next_conn: 0,
                closed: false,
            }),
            persist,
            hello,
            ep,
        })
    }

    /// Session id.
    #[must_use]
    pub fn id(&self) -> SessionId {
        self.lock().state.id
    }

    /// Session display name.
    #[must_use]
    pub fn name(&self) -> String {
        self.lock().state.name.clone()
    }

    /// Join requests waiting for an owner.
    #[must_use]
    pub fn pending(&self) -> Vec<JoinRequest> {
        self.lock().state.pending().to_vec()
    }

    /// A `cc1…` invite ticket pointing to this coordinator's endpoint, with a fresh one-time
    /// secret if the session accepts tickets.
    ///
    /// # Errors
    /// The coordinator has no endpoint.
    pub fn invite(&self) -> anyhow::Result<String> {
        let ep = self.ep.as_ref().context("this coordinator cannot invite")?;
        let mut g = self.lock();
        let secret = g.state.policy.tickets.then(|| {
            let s: [u8; 16] = rand::random();
            g.state.add_ticket(s, Instant::now() + DEFAULT_TICKET_TTL);
            s
        });
        let ticket = InviteTicket {
            addr: ep.addr(),
            session: g.state.id,
            secret,
        };
        Ok(ticket.to_string())
    }

    /// Approve a pending request: the device becomes a trusted member and is welcomed.
    ///
    /// # Errors
    /// Unknown request id.
    pub fn approve(&self, request: u64) -> anyhow::Result<()> {
        let mut g = self.lock();
        let device = g.state.approve(request)?;
        if let Some(conn) = g.waiting.remove(&device) {
            g.links.insert(device, conn);
            g.welcome(device);
        }
        g.broadcast();
        self.save(&g);
        Ok(())
    }

    /// Deny a pending request: the device gets `Rejected` and its link is closed.
    ///
    /// # Errors
    /// Unknown request id.
    pub fn deny(&self, request: u64) -> anyhow::Result<()> {
        let mut g = self.lock();
        let device = g.state.deny(request)?;
        if let Some(conn) = g.waiting.remove(&device) {
            let _ = conn.tx.send(FromCoord::Rejected {
                reason: RejectReason::Denied,
            });
        }
        Ok(())
    }

    /// End the session on purpose: every member gets `Closed`, links close, new ones are refused.
    pub fn close(&self) {
        let mut g = self.lock();
        g.closed = true;
        for c in g.links.values().chain(g.waiting.values()) {
            let _ = c.tx.send(FromCoord::Closed);
        }
        g.links.clear();
        g.waiting.clear();
    }

    /// An in-process link for the host's own daemon (`me`, introduced by `hello`). Serving it
    /// runs on a spawned task.
    #[must_use]
    pub fn connect_local(self: &Arc<Self>, me: DeviceId, hello: Hello) -> Link<FromCoord, ToCoord> {
        let (member_side, coord_side) = Link::pair((me, hello), (me, self.hello.clone()));
        tokio::spawn(Arc::clone(self).serve(coord_side));
        member_side
    }

    /// Serve one member link until it ends.
    #[allow(clippy::too_many_lines)] // one flat match over the protocol's messages
    pub async fn serve(self: Arc<Self>, link: Link<ToCoord, FromCoord>) {
        let Link {
            peer,
            hello,
            tx,
            mut rx,
            ..
        } = link;
        let conn_id = {
            let mut g = self.lock();
            if g.closed {
                return;
            }
            g.next_conn += 1;
            g.next_conn
        };
        let mut tx = Some(tx);
        let mut monitors = Vec::new();
        while let Some(msg) = rx.recv().await {
            let mut g = self.lock();
            let linked = g.links.get(&peer).is_some_and(|c| c.id == conn_id);
            let owner = linked && g.is_owner(peer);
            match msg {
                ToCoord::Monitors(m) => {
                    monitors.clone_from(&m);
                    if linked && g.state.update_monitors(peer, m).is_ok() {
                        g.broadcast();
                        self.save(&g);
                    }
                }
                ToCoord::Join {
                    session,
                    auth,
                    addr,
                } => {
                    let Some(tx) = tx.take() else { continue };
                    let request = JoinMsg {
                        peer,
                        hello: &hello,
                        monitors: monitors.clone(),
                        session,
                        auth,
                        addr,
                    };
                    if !self.join(&mut g, request, Conn { id: conn_id, tx }) {
                        break;
                    }
                }
                ToCoord::Create { .. } => {
                    // Only a server creates sessions, before a coordinator exists.
                    if let Some(tx) = tx.take() {
                        let _ = tx.send(FromCoord::Rejected {
                            reason: RejectReason::NotAllowed,
                        });
                        break;
                    }
                }
                ToCoord::MoveDevice {
                    base_version,
                    device,
                    origin,
                } => {
                    if !linked {
                        continue;
                    }
                    match g.state.move_device(device, base_version, origin) {
                        Ok(()) => {
                            g.broadcast();
                            self.save(&g);
                        }
                        Err(e) => {
                            info!(%peer, "layout edit rejected: {e}");
                            let layout = g.state.layout().clone();
                            g.send(peer, FromCoord::Layout(layout));
                        }
                    }
                }
                ToCoord::Decide { request, approve } if owner => {
                    drop(g);
                    let r = if approve {
                        self.approve(request)
                    } else {
                        self.deny(request)
                    };
                    if let Err(e) = r {
                        self.lock().send(peer, error(e));
                    }
                }
                ToCoord::Invite if owner => {
                    drop(g);
                    let msg = match self.invite() {
                        Ok(ticket) => FromCoord::Invite { ticket },
                        Err(e) => error(e),
                    };
                    self.lock().send(peer, msg);
                }
                ToCoord::Decide { .. } | ToCoord::Invite => {
                    if linked {
                        g.send(peer, error("only the session owner can do this"));
                    }
                }
                ToCoord::SavePreset { name } => {
                    if linked {
                        g.state.save_preset(name);
                        g.broadcast_presets();
                        self.save(&g);
                    }
                }
                ToCoord::ApplyPreset { name } => {
                    if linked {
                        match g.state.apply_preset(&name) {
                            Ok(()) => {
                                g.broadcast();
                                self.save(&g);
                            }
                            Err(e) => g.send(peer, error(e)),
                        }
                    }
                }
                ToCoord::DeletePreset { name } => {
                    if linked {
                        match g.state.delete_preset(&name) {
                            Ok(()) => {
                                g.broadcast_presets();
                                self.save(&g);
                            }
                            Err(e) => g.send(peer, error(e)),
                        }
                    }
                }
                ToCoord::Leave => {
                    if linked {
                        g.state.leave(peer);
                        g.links.remove(&peer);
                        g.addrs.remove(&peer);
                        g.broadcast();
                        self.save(&g);
                    }
                    break;
                }
            }
        }
        let mut g = self.lock();
        let mine = |c: Option<&Conn>| c.is_some_and(|c| c.id == conn_id);
        if mine(g.links.get(&peer)) {
            g.links.remove(&peer);
            g.state.disconnect(peer);
            g.broadcast();
            self.save(&g);
        } else if mine(g.waiting.get(&peer)) {
            g.waiting.remove(&peer);
            let version = g.state.layout().version;
            g.state.disconnect(peer);
            // A remembered arrangement may have come back.
            if g.state.layout().version != version {
                g.broadcast();
                self.save(&g);
            }
        }
    }

    /// Handle a join; `false` if it was rejected (the link ends).
    fn join(&self, g: &mut Inner, m: JoinMsg<'_>, conn: Conn) -> bool {
        if m.session != g.state.id {
            let _ = conn.tx.send(FromCoord::Rejected {
                reason: RejectReason::NotAllowed,
            });
            return false;
        }
        let outcome = g.state.join(
            m.peer,
            m.hello.name.clone(),
            m.hello.color,
            m.monitors,
            &m.auth,
            Instant::now(),
        );
        info!(peer = %m.peer, name = %m.hello.name, ?outcome, "join request");
        match outcome {
            JoinOutcome::Accepted => {
                g.addrs.insert(m.peer, m.addr);
                g.links.insert(m.peer, conn);
                g.welcome(m.peer);
                g.broadcast();
                self.save(g);
            }
            JoinOutcome::Pending { request } => {
                g.addrs.insert(m.peer, m.addr);
                let _ = conn.tx.send(FromCoord::Pending);
                g.waiting.insert(m.peer, conn);
                if let Some(r) = g.state.pending().iter().find(|r| r.id == request) {
                    let msg = FromCoord::JoinRequest(r.clone());
                    for (d, c) in &g.links {
                        if g.is_owner(*d) {
                            let _ = c.tx.send(msg.clone());
                        }
                    }
                }
            }
            JoinOutcome::Rejected(reason) => {
                let _ = conn.tx.send(FromCoord::Rejected { reason });
                return false;
            }
        }
        true
    }

    /// Lock the state. A poisoned lock (a panic elsewhere) is recovered: the state machine has
    /// no invariants a half-done call could break that persisting it would make worse.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Persist the session (best effort, logged).
    fn save(&self, g: &Inner) {
        if let Some(path) = &self.persist
            && let Err(e) = save_session(path, &g.state)
        {
            warn!("persisting session to {}: {e:#}", path.display());
        }
    }
}

/// A [`FromCoord::Error`].
fn error(e: impl std::fmt::Display) -> FromCoord {
    FromCoord::Error {
        message: e.to_string(),
    }
}

impl Inner {
    /// Whether `device` owns the session.
    fn is_owner(&self, device: DeviceId) -> bool {
        self.host == Some(device) || self.state.is_owner(device)
    }

    /// Send to one online member.
    fn send(&self, device: DeviceId, msg: FromCoord) {
        if let Some(c) = self.links.get(&device) {
            let _ = c.tx.send(msg);
        }
    }

    /// Send `Welcome` to a new member, and an owner the requests waiting for it.
    fn welcome(&self, device: DeviceId) {
        let owner = self.is_owner(device);
        self.send(
            device,
            FromCoord::Welcome {
                session: self.state.id,
                session_name: self.state.name.clone(),
                members: self.state.members().to_vec(),
                layout: self.state.layout().clone(),
                owner,
                presets: self.state.presets(),
            },
        );
        if owner {
            for r in self.state.pending() {
                self.send(device, FromCoord::JoinRequest(r.clone()));
            }
        }
    }

    /// Push members, layout and peer addresses to every online member.
    fn broadcast(&self) {
        let members = self.state.members().to_vec();
        let layout = self.state.layout().clone();
        let peers: Vec<EndpointAddr> = self
            .links
            .keys()
            .filter_map(|d| self.addrs.get(d).cloned())
            .collect();
        for c in self.links.values() {
            let _ = c.tx.send(FromCoord::Members(members.clone()));
            let _ = c.tx.send(FromCoord::Layout(layout.clone()));
            let _ = c.tx.send(FromCoord::Peers(peers.clone()));
        }
    }

    /// Push the preset names to every online member.
    fn broadcast_presets(&self) {
        let presets = self.state.presets();
        for c in self.links.values() {
            let _ = c.tx.send(FromCoord::Presets(presets.clone()));
        }
    }
}

/// Write `state` as JSON to `path` (atomically: temp file + rename).
///
/// # Errors
/// I/O errors.
pub fn save_session(path: &Path, state: &SessionState) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(state)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Load a persisted session; every member starts offline.
///
/// # Errors
/// I/O or parse errors.
pub fn load_session(path: &Path) -> anyhow::Result<SessionState> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let mut state: SessionState = serde_json::from_slice(&bytes)?;
    state.set_all_offline();
    Ok(state)
}

/// Every session persisted in `dir` (`*.json`); unreadable files are logged and skipped.
#[must_use]
pub fn load_sessions(dir: &Path) -> Vec<SessionState> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| {
            load_session(&p)
                .inspect_err(|e| warn!("ignoring {}: {e:#}", p.display()))
                .ok()
        })
        .collect()
}

/// The `common-cursor/coord/1` protocol handler: serves the currently hosted coordinator, if
/// any. Clones share the slot.
#[derive(Clone, Debug, Default)]
pub struct CoordSlot(Arc<Mutex<Option<Arc<Coordinator>>>>);

impl CoordSlot {
    /// Set or clear the hosted coordinator.
    pub fn set(&self, coordinator: Option<Arc<Coordinator>>) {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = coordinator;
    }

    /// The hosted coordinator.
    #[must_use]
    pub fn get(&self) -> Option<Arc<Coordinator>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl ProtocolHandler for CoordSlot {
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        let Some(c) = self.get() else {
            conn.close(VarInt::from_u32(3), b"not hosting");
            return Ok(());
        };
        let link = link::accept(conn, &c.hello)
            .await
            .map_err(|e| AcceptError::from_boxed(e.into()))?;
        tokio::spawn(c.serve(link));
        Ok(())
    }
}

#[cfg(test)]
mod tests;
