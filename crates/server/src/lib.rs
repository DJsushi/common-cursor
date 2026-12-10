//! `common-cursor-server`: a standalone coordinator for many sessions (PLAN.md §16.3).
//!
//! One iroh endpoint serves `common-cursor/coord/1`. Each connection is dispatched on its first
//! `Join` (to the session's [`Coordinator`]) or `Create` (a new session owned by the creator).
//! Every session is persisted in `<state_dir>/sessions/<id>.json` and loaded again at start, so
//! members rejoin after a restart. In private mode only devices on the allow-list get past
//! accept. Members reach the server through its endpoint ticket, which [`Server::ticket`]
//! returns and the binary prints at startup.

pub mod config;
#[cfg(feature = "relay")]
mod relay;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::Context;
use cc_core::DeviceId;
use cc_core::session::{
    JoinAuth, JoinPolicy, RejectReason, SessionId, SessionState, hash_password,
};
use cc_net::coordinator::{Coordinator, load_sessions, save_session};
use cc_net::endpoint::{EndpointConfig, bind, load_or_create_key};
use cc_net::link::{self, Link};
use cc_net::wire::{FromCoord, Hello, NewPolicy, PROTO_VERSION, ToCoord};
use cc_net::{ALPN_COORD, Endpoint, RelayConfig, device_id};
use iroh::endpoint::{Connection, VarInt};
use iroh::protocol::{AcceptError, ProtocolHandler, Router};
use iroh_tickets::endpoint::EndpointTicket;
use tokio::sync::mpsc;
use tracing::{info, warn};

pub use config::{Config, Mode};

/// How long to wait for a relay before building the ticket (so it carries the relay URL).
const ONLINE_WAIT: Duration = Duration::from_secs(5);

/// A running server.
#[derive(Debug)]
pub struct Server {
    /// Accept loop of the endpoint.
    router: Router,
    /// The embedded relay, kept alive while the server runs.
    #[cfg(feature = "relay")]
    _relay: Option<iroh_relay::server::Server>,
}

impl Server {
    /// The endpoint ticket members paste into `CreateOnServer`.
    #[must_use]
    pub fn ticket(&self) -> String {
        EndpointTicket::new(self.router.endpoint().addr()).to_string()
    }

    /// The server's device id.
    #[must_use]
    pub fn device(&self) -> DeviceId {
        device_id(self.router.endpoint().id())
    }

    /// Stop accepting and close every connection. Sessions stay persisted; members rejoin when
    /// the server is back (this is not `Closed`).
    pub async fn shutdown(self) {
        if let Err(e) = self.router.shutdown().await {
            warn!("router shutdown: {e}");
        }
    }
}

/// Start the server: key, endpoint, persisted sessions, optional relay.
///
/// # Errors
/// Key file, endpoint or relay startup errors.
pub async fn start(config: &Config) -> anyhow::Result<Server> {
    #[cfg(feature = "relay")]
    let relay = match &config.relay_server {
        Some(r) => Some(relay::spawn(r, &config.state_dir).await?),
        None => None,
    };
    #[cfg(not(feature = "relay"))]
    if config.relay_server.is_some() {
        anyhow::bail!("[relay_server] needs common-cursor-server built with the `relay` feature");
    }

    let secret = load_or_create_key(&config.state_dir.join("server.key"))?;
    let ep = bind(&EndpointConfig {
        secret,
        relay: config.relay.clone(),
        bind: config.bind,
    })
    .await?;
    if config.relay != RelayConfig::Disabled {
        let _ = tokio::time::timeout(ONLINE_WAIT, ep.online()).await;
    }
    let sessions = Arc::new(Sessions {
        coords: Mutex::default(),
        dir: config.state_dir.join("sessions"),
        hello: Hello {
            proto: PROTO_VERSION,
            name: config.name.clone(),
            color: [0x80, 0x80, 0x80],
        },
        ep: ep.clone(),
        allow: (config.mode == Mode::Private).then(|| config.allow.iter().copied().collect()),
    });
    for state in load_sessions(&sessions.dir) {
        sessions.add(state);
    }
    if config.mode == Mode::Private && config.allow.is_empty() {
        warn!("private mode with an empty allow-list: nobody can connect");
    }
    info!(
        device = %device_id(ep.id()),
        sessions = sessions.lock().len(),
        mode = ?config.mode,
        "server ready"
    );
    let router = Router::builder(ep)
        .accept(ALPN_COORD, Handler(sessions))
        .spawn();
    Ok(Server {
        router,
        #[cfg(feature = "relay")]
        _relay: relay,
    })
}

/// Every session of the server.
#[derive(Debug)]
struct Sessions {
    /// The coordinators by session id.
    coords: Mutex<HashMap<SessionId, Arc<Coordinator>>>,
    /// Where sessions are persisted.
    dir: PathBuf,
    /// Hello sent to members.
    hello: Hello,
    /// The endpoint (invite tickets point to it).
    ep: Endpoint,
    /// Private mode: the only devices that may connect.
    allow: Option<BTreeSet<DeviceId>>,
}

impl Sessions {
    /// Lock the map (a poisoned lock is recovered: it only maps ids to coordinators).
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<SessionId, Arc<Coordinator>>> {
        self.coords.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Serve `state` from now on.
    fn add(&self, state: SessionState) -> Arc<Coordinator> {
        let id = state.id;
        let c = Coordinator::new(
            state,
            Some(self.dir.join(format!("{id}.json"))),
            self.hello.clone(),
            Some(self.ep.clone()),
            None,
        );
        self.lock().insert(id, c.clone());
        c
    }

    /// A new session owned (and trusted) by `owner`, persisted at once.
    fn create(
        &self,
        owner: DeviceId,
        name: String,
        policy: NewPolicy,
    ) -> anyhow::Result<Arc<Coordinator>> {
        anyhow::ensure!(!name.trim().is_empty(), "a session needs a name");
        let password_hash = policy
            .password
            .map(|pw| hash_password(&pw, &rand::random()))
            .transpose()?;
        let policy = JoinPolicy {
            approval: policy.approval,
            tickets: policy.tickets,
            password_hash,
        };
        let state = SessionState::new(SessionId(rand::random()), name, policy, owner);
        save_session(&self.dir.join(format!("{}.json", state.id)), &state)
            .context("persisting the new session")?;
        info!(session = %state.id, name = %state.name, %owner, "session created");
        Ok(self.add(state))
    }

    /// Read a new link up to its `Join` or `Create`, then hand it to that session's coordinator.
    async fn dispatch(self: Arc<Self>, mut link: Link<ToCoord, FromCoord>) {
        let mut monitors = None;
        while let Some(msg) = link.rx.recv().await {
            let (c, join) = match msg {
                ToCoord::Monitors(m) => {
                    monitors = Some(m);
                    continue;
                }
                ToCoord::Join { session, .. } => {
                    let found = self.lock().get(&session).cloned();
                    let Some(c) = found else {
                        reject(&link);
                        return;
                    };
                    (c, msg)
                }
                ToCoord::Create { name, policy, addr } => {
                    match self.create(link.peer, name, policy) {
                        Ok(c) => {
                            let session = c.id();
                            let join = ToCoord::Join {
                                session,
                                auth: JoinAuth::None,
                                addr,
                            };
                            (c, join)
                        }
                        Err(e) => {
                            warn!(peer = %link.peer, "create refused: {e:#}");
                            reject(&link);
                            return;
                        }
                    }
                }
                // Nothing else means anything before joining.
                _ => continue,
            };
            let first = monitors.into_iter().map(ToCoord::Monitors).chain([join]);
            c.serve(prepend(link, first)).await;
            return;
        }
    }
}

/// Refuse a link before it joined.
fn reject(link: &Link<ToCoord, FromCoord>) {
    let _ = link.tx.send(FromCoord::Rejected {
        reason: RejectReason::NotAllowed,
    });
}

/// `link` with `first` put back in front of its unread messages.
fn prepend(
    mut link: Link<ToCoord, FromCoord>,
    first: impl IntoIterator<Item = ToCoord>,
) -> Link<ToCoord, FromCoord> {
    let (tx, rx) = mpsc::unbounded_channel();
    for m in first {
        let _ = tx.send(m);
    }
    let mut rest = std::mem::replace(&mut link.rx, rx);
    tokio::spawn(async move {
        while let Some(m) = rest.recv().await {
            if tx.send(m).is_err() {
                break;
            }
        }
    });
    link
}

/// The `common-cursor/coord/1` handler of the server.
#[derive(Clone, Debug)]
struct Handler(Arc<Sessions>);

impl ProtocolHandler for Handler {
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        let peer = device_id(conn.remote_id());
        if let Some(allow) = &self.0.allow
            && !allow.contains(&peer)
        {
            info!(%peer, "refused: not on the allow-list");
            conn.close(VarInt::from_u32(4), b"not allowed");
            return Ok(());
        }
        let link = link::accept(conn, &self.0.hello)
            .await
            .map_err(|e| AcceptError::from_boxed(e.into()))?;
        tokio::spawn(Arc::clone(&self.0).dispatch(link));
        Ok(())
    }
}
