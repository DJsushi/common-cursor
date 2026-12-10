//! Session side of the daemon: hosting, joining, leaving, and what the coordinator tells us.
//! Owner and preset requests are in `owner`.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context, bail};
use cc_core::layout::Layout;
use cc_core::session::{JoinAuth, JoinPolicy, SessionId, SessionState, hash_password};
use cc_core::{DeviceId, Point};
use cc_ipc::{
    Event, HostPolicy, JoinTarget, LanSession, ResponseBody, Secret, SessionInfo, Status,
};
use cc_net::coordinator::{Coordinator, load_sessions};
use cc_net::discovery::{LanAd, advertise};
use cc_net::link::{self, Link};
use cc_net::ticket::InviteTicket;
use cc_net::wire::{FromCoord, NewPolicy, ToCoord};
use cc_net::{ALPN_COORD, Endpoint, EndpointAddr, RelayConfig};
use iroh_tickets::endpoint::EndpointTicket;
use tokio::sync::oneshot;
use tracing::{info, warn};

use crate::actor::{Daemon, LinkTx, Msg, Session, attach, error};

/// How long to wait for a relay before telling the coordinator our address.
const ONLINE_WAIT: Duration = Duration::from_secs(3);

/// First wait before redialing a lost coordinator; doubles per failed attempt.
const REJOIN_MIN: Duration = Duration::from_secs(1);
/// Longest wait between rejoin attempts.
const REJOIN_MAX: Duration = Duration::from_secs(30);

impl Daemon {
    /// Host a new session (or resume a persisted one with the same name).
    pub(crate) fn host(&mut self, name: String, policy: &HostPolicy) -> ResponseBody {
        if self.session.is_some() {
            return error("already in a session; leave it first");
        }
        let password_hash = match &policy.password {
            Some(Secret(pw)) => match hash_password(pw, &rand::random()) {
                Ok(h) => Some(h),
                Err(e) => return error(e.to_string()),
            },
            None => None,
        };
        let policy = JoinPolicy {
            approval: policy.approval,
            tickets: policy.tickets,
            password_hash,
        };
        let dir = self.config.state_dir.join("sessions");
        let persisted = load_sessions(&dir).into_iter().find(|s| s.name == name);
        let state = match persisted {
            Some(mut s) => {
                info!(session = %s.id, "resuming persisted session");
                s.policy = policy;
                s
            }
            None => SessionState::new(SessionId(rand::random()), name.clone(), policy, self.me),
        };
        let id = state.id;
        let c = Coordinator::new(
            state,
            Some(dir.join(format!("{id}.json"))),
            self.hello.clone(),
            Some(self.ep.clone()),
            Some(self.me),
        );
        self.coord_slot.set(Some(c.clone()));
        self.hosting = Some(c.clone());

        let (me, hello) = (self.me, self.hello.clone());
        let join = self.join_msgs(id, JoinAuth::None);
        let connect = async move {
            let link = c.connect_local(me, hello);
            join.send(&link).await;
            Ok(link)
        };
        self.open_session(id, name.clone(), connect, None, None);
        advertise(&self.ep, Some(&LanAd { session: id, name }));
        ResponseBody::Ok
    }

    /// Stop hosting: every member is disconnected.
    pub(crate) async fn stop_hosting(&mut self) -> ResponseBody {
        let Some(c) = self.hosting.take() else {
            return error("not hosting a session");
        };
        c.close();
        self.coord_slot.set(None);
        advertise(&self.ep, None);
        self.leave_locally().await;
        ResponseBody::Ok
    }

    /// Start joining a session; `reply` is answered on the coordinator's first answer.
    pub(crate) fn join(
        &mut self,
        target: JoinTarget,
        password: Option<Secret>,
        reply: oneshot::Sender<ResponseBody>,
    ) {
        let resolved = (|| -> anyhow::Result<_> {
            if self.session.is_some() {
                bail!("already in a session; leave it first");
            }
            Ok(match target {
                JoinTarget::Lan { host } => {
                    let lan = self.lan.as_ref().context("LAN discovery is off")?;
                    let (addr, ad) = lan.find(host).context("no such session on the LAN")?;
                    (addr, ad.session, ad.name, None)
                }
                JoinTarget::Ticket { ticket } => {
                    let t: InviteTicket = ticket.parse().context("invalid ticket")?;
                    (t.addr, t.session, String::new(), t.secret)
                }
            })
        })();
        let (addr, id, name, secret) = match resolved {
            Ok(r) => r,
            Err(e) => {
                let _ = reply.send(error(format!("{e:#}")));
                return;
            }
        };
        let auth = match (secret, password) {
            (Some(s), _) => JoinAuth::Ticket(s),
            (None, Some(Secret(pw))) => JoinAuth::Password(pw),
            (None, None) => JoinAuth::None,
        };
        let join = self.join_msgs(id, auth);
        self.dial_session(addr, id, name, join, reply);
    }

    /// Create a session on a server (its endpoint ticket) and join it as the owner; `reply` is
    /// answered like for [`Self::join`].
    pub(crate) fn create_on_server(
        &mut self,
        server: &str,
        name: String,
        policy: HostPolicy,
        reply: oneshot::Sender<ResponseBody>,
    ) {
        if self.session.is_some() {
            let _ = reply.send(error("already in a session; leave it first"));
            return;
        }
        let addr = match server.trim().parse::<EndpointTicket>() {
            Ok(t) => EndpointAddr::from(t),
            Err(e) => {
                let _ = reply.send(error(format!("invalid server ticket: {e}")));
                return;
            }
        };
        let policy = NewPolicy {
            approval: policy.approval,
            tickets: policy.tickets,
            password: policy.password.map(|Secret(pw)| pw),
        };
        let create = self.first_msgs(move |addr| ToCoord::Create { name, policy, addr });
        // The real id arrives with `Welcome`.
        self.dial_session(addr, SessionId([0; 16]), String::new(), create, reply);
    }

    /// Dial a remote coordinator, send `first` and record the session.
    fn dial_session(
        &mut self,
        addr: EndpointAddr,
        id: SessionId,
        name: String,
        first: JoinMsgs,
        reply: oneshot::Sender<ResponseBody>,
    ) {
        let (ep, hello) = (self.ep.clone(), self.hello.clone());
        let rejoin_addr = addr.clone();
        let connect = async move {
            let link = link::connect(&ep, addr, ALPN_COORD, &hello).await?;
            first.send(&link).await;
            Ok(link)
        };
        self.open_session(id, name, connect, Some(reply), Some(rejoin_addr));
    }

    /// `Monitors` then `Join`: the first messages of a fresh coordinator link.
    fn join_msgs(&self, session: SessionId, auth: JoinAuth) -> JoinMsgs {
        self.first_msgs(move |addr| ToCoord::Join {
            session,
            auth,
            addr,
        })
    }

    /// `Monitors` then the message `msg` builds from our address.
    fn first_msgs(&self, msg: impl FnOnce(EndpointAddr) -> ToCoord + Send + 'static) -> JoinMsgs {
        JoinMsgs {
            ep: self.ep.clone(),
            wait: self.config.relay != RelayConfig::Disabled,
            monitors: self.monitors.clone(),
            msg: Box::new(msg),
        }
    }

    /// Record the session and run its coordinator link.
    fn open_session<F>(
        &mut self,
        id: SessionId,
        name: String,
        connect: F,
        join_reply: Option<oneshot::Sender<ResponseBody>>,
        rejoin_addr: Option<EndpointAddr>,
    ) where
        F: Future<Output = anyhow::Result<Link<FromCoord, ToCoord>>> + Send + 'static,
    {
        let generation = self.generation();
        let tx = attach(&self.tx, connect, move |m| Msg::Coord(generation, m));
        self.session = Some(Session {
            id,
            name,
            joined: false,
            members: Vec::new(),
            layout: Layout::default(),
            addrs: HashMap::new(),
            coord: LinkTx { generation, tx },
            join_reply,
            rejoin_addr,
            rejoin_guard: None,
            owner: false,
            presets: Vec::new(),
            requests: Vec::new(),
            invite_reply: None,
        });
    }

    /// The coordinator link dropped after we had joined: redial it with backoff. Trusted
    /// members rejoin without credentials. The session stays, but not joined, until `Welcome`.
    async fn start_rejoin(&mut self, addr: EndpointAddr) {
        warn!("coordinator link lost; rejoining");
        self.reset_links().await;
        let generation = self.generation();
        let (ep, hello) = (self.ep.clone(), self.hello.clone());
        let Some(id) = self.session.as_ref().map(|s| s.id) else {
            return;
        };
        let join = self.join_msgs(id, JoinAuth::None);
        let (guard, mut cancelled) = oneshot::channel::<()>();
        let connect = async move {
            let mut delay = REJOIN_MIN;
            loop {
                tokio::select! {
                    _ = &mut cancelled => bail!("rejoin cancelled"),
                    () = tokio::time::sleep(delay) => {}
                }
                match link::connect(&ep, addr.clone(), ALPN_COORD, &hello).await {
                    Ok(link) => {
                        join.send(&link).await;
                        return Ok(link);
                    }
                    Err(e) => warn!("rejoin failed: {e:#}"),
                }
                delay = (delay * 2).min(REJOIN_MAX);
            }
        };
        let tx = attach(&self.tx, connect, move |m| Msg::Coord(generation, m));
        if let Some(s) = self.session.as_mut() {
            s.joined = false;
            s.members.clear();
            s.addrs.clear();
            s.layout = Layout::default();
            s.coord = LinkTx { generation, tx };
            s.rejoin_guard = Some(guard);
        }
        self.emit(Event::StatusChanged(self.status()));
    }

    /// Leave the current session (stop hosting if we host it).
    pub(crate) async fn leave_session(&mut self) -> ResponseBody {
        if self.hosting.is_some() {
            return self.stop_hosting().await;
        }
        let Some(s) = &self.session else {
            return error("not in a session");
        };
        let _ = s.coord.tx.send(ToCoord::Leave);
        self.leave_locally().await;
        ResponseBody::Ok
    }

    /// Forget the session and drop its links.
    pub(crate) async fn leave_locally(&mut self) {
        if let Some(mut s) = self.session.take()
            && let Some(r) = s.join_reply.take()
        {
            let _ = r.send(error("the session ended before we joined"));
        }
        self.reset_links().await;
    }

    /// Drop every peer link, release capture and held input, disarm.
    async fn reset_links(&mut self) {
        let peers: Vec<DeviceId> = self.incoming.keys().copied().collect();
        for p in peers {
            self.drop_incoming(p).await;
        }
        self.control.clear();
        self.outgoing.clear();
        if self.target.is_some() {
            self.release_capture(None).await;
        }
        self.floor.set_layout(Layout::default());
        self.paths.clear();
        self.rearm().await;
        self.emit(Event::StatusChanged(self.status()));
    }

    /// Ask the coordinator to move a device.
    pub(crate) fn move_device(&self, device: DeviceId, origin: Point) -> ResponseBody {
        match &self.session {
            Some(s) if s.joined => {
                let _ = s.coord.tx.send(ToCoord::MoveDevice {
                    base_version: s.layout.version,
                    device,
                    origin,
                });
                ResponseBody::Ok
            }
            _ => error("not in a session"),
        }
    }

    /// Sessions advertised on the LAN.
    pub(crate) fn lan_sessions(&self) -> ResponseBody {
        let sessions = self.lan.as_ref().map_or_else(Vec::new, |lan| {
            lan.sessions()
                .into_iter()
                .map(|(host, _, ad)| LanSession {
                    host,
                    session: ad.session,
                    name: ad.name,
                })
                .collect()
        });
        ResponseBody::Sessions { sessions }
    }

    /// Current status.
    pub(crate) fn status(&self) -> Status {
        Status {
            device: self.me,
            name: self.hello.name.clone(),
            platform: self.platform.as_ref().map(|p| p.name().to_owned()),
            locked: self.locked,
            session: self
                .session
                .as_ref()
                .filter(|s| s.joined)
                .map(|s| SessionInfo {
                    id: s.id,
                    name: s.name.clone(),
                    hosting: self.hosting.is_some(),
                    owner: s.owner,
                    members: s.members.clone(),
                    layout: s.layout.clone(),
                    presets: s.presets.clone(),
                }),
            floor_owner: self.floor_owner,
            paths: self.paths.values().cloned().collect(),
            permissions: self
                .permissions
                .iter()
                .map(|(&device, &level)| cc_ipc::DevicePermission { device, level })
                .collect(),
        }
    }

    /// A message from the coordinator link (`None`: it closed).
    pub(crate) async fn on_coord(&mut self, generation: u64, msg: Option<FromCoord>) {
        let Some(s) = self
            .session
            .as_mut()
            .filter(|s| s.coord.generation == generation)
        else {
            return;
        };
        let reply = s.join_reply.take();
        match msg {
            None => {
                if s.joined
                    && self.hosting.is_none()
                    && let Some(addr) = s.rejoin_addr.clone()
                {
                    self.start_rejoin(addr).await;
                    return;
                }
                answer(reply, error("could not reach the session's coordinator"));
                warn!("coordinator link closed");
                if let Some(c) = self.hosting.take() {
                    c.close();
                    self.coord_slot.set(None);
                }
                self.leave_locally().await;
            }
            Some(FromCoord::Rejected { reason }) => {
                answer(reply, error(format!("join refused: {reason}")));
                self.leave_locally().await;
            }
            Some(FromCoord::Pending) => {
                answer(reply, ResponseBody::Ok);
                info!("waiting for the host's approval");
            }
            Some(FromCoord::Welcome {
                session,
                session_name,
                members,
                layout,
                owner,
                presets,
            }) => {
                answer(reply, ResponseBody::Ok);
                info!(%session, name = %session_name, owner, "joined");
                s.joined = true;
                s.id = session;
                s.name = session_name;
                s.owner = owner;
                s.presets = presets;
                // The coordinator sends an owner every waiting request after `Welcome`.
                s.requests.clear();
                self.set_members(members).await;
                self.set_layout(layout).await;
                self.emit(Event::StatusChanged(self.status()));
            }
            Some(FromCoord::Closed) => {
                answer(reply, error("the session was closed"));
                info!("the session was closed");
                self.leave_locally().await;
            }
            Some(FromCoord::JoinRequest(r)) => {
                s.join_reply = reply;
                // A hosted session's requests are read from its coordinator directly.
                if self.hosting.is_none() {
                    s.requests.retain(|q| q.id != r.id);
                    s.requests.push(r.clone());
                }
                self.emit(Event::JoinRequest(r));
            }
            Some(FromCoord::Invite { ticket }) => {
                s.join_reply = reply;
                answer(s.invite_reply.take(), ResponseBody::Ticket { ticket });
            }
            Some(FromCoord::Presets(p)) => {
                s.join_reply = reply;
                s.presets = p;
                self.emit(Event::StatusChanged(self.status()));
            }
            Some(FromCoord::Error { message }) => {
                s.join_reply = reply;
                warn!("coordinator refused a request: {message}");
                // shortcut: errors carry no request id; one waiting `Invite` takes the next
                // error. Add ids to the protocol if more requests start waiting for answers.
                answer(s.invite_reply.take(), error(message));
            }
            Some(FromCoord::Members(m)) => {
                s.join_reply = reply;
                self.set_members(m).await;
            }
            Some(FromCoord::Layout(l)) => {
                s.join_reply = reply;
                self.set_layout(l).await;
            }
            Some(FromCoord::Peers(addrs)) => {
                s.join_reply = reply;
                s.addrs = addrs
                    .into_iter()
                    .map(|a| (cc_net::device_id(a.id), a))
                    .collect();
            }
        }
    }

    /// New member list. Senders that are no longer online members are dropped: we only take
    /// input from authenticated members of the current session.
    async fn set_members(&mut self, members: Vec<cc_core::session::Member>) {
        let Some(s) = self.session.as_mut() else {
            return;
        };
        s.members.clone_from(&members);
        let gone: Vec<DeviceId> = self
            .incoming
            .keys()
            .filter(|d| !self.is_online_member(**d))
            .copied()
            .collect();
        for d in gone {
            self.drop_incoming(d).await;
        }
        self.emit(Event::MembersChanged { members });
    }

    /// New layout: update floor control and barriers.
    async fn set_layout(&mut self, layout: Layout) {
        let Some(s) = self.session.as_mut() else {
            return;
        };
        s.layout = layout.clone();
        self.floor.set_layout(layout.clone());
        self.rearm().await;
        self.emit(Event::LayoutChanged { layout });
    }

    /// Whether `device` is an online member of the session we joined (never ourselves).
    pub(crate) fn is_online_member(&self, device: DeviceId) -> bool {
        device != self.me
            && self.session.as_ref().is_some_and(|s| {
                s.joined && s.members.iter().any(|m| m.device == device && m.online)
            })
    }
}

/// Answer a pending `Join` request, if any.
fn answer(reply: Option<oneshot::Sender<ResponseBody>>, r: ResponseBody) {
    if let Some(reply) = reply {
        let _ = reply.send(r);
    }
}

/// The first messages on a coordinator link: `Monitors`, then `Join` or `Create`.
struct JoinMsgs {
    /// Our endpoint (its address goes into the message).
    ep: Endpoint,
    /// Give the endpoint a moment to reach its relay first, so the address is complete.
    wait: bool,
    /// Our monitors.
    monitors: Vec<cc_core::Rect>,
    /// Builds the `Join` or `Create` from our address.
    msg: Box<dyn FnOnce(EndpointAddr) -> ToCoord + Send>,
}

impl JoinMsgs {
    /// Send them on `link`.
    async fn send(self, link: &Link<FromCoord, ToCoord>) {
        if self.wait {
            let _ = tokio::time::timeout(ONLINE_WAIT, self.ep.online()).await;
        }
        let _ = link.tx.send(ToCoord::Monitors(self.monitors));
        let _ = link.tx.send((self.msg)(self.ep.addr()));
    }
}
