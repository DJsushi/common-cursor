//! Starting a daemon and talking to it: [`start`] and [`Handle`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use cc_core::floor::Floor;
use cc_core::layout::Layout;
use cc_core::platform::Platform;
use cc_core::{DeviceId, Ghost};
use cc_ipc::{Event, RequestBody, ResponseBody};
use cc_net::coordinator::CoordSlot;
use cc_net::discovery::Lan;
use cc_net::link;
use cc_net::wire::{Hello, PROTO_VERSION};
use cc_net::{ALPN_COORD, ALPN_INPUT, EndpointAddr};
use iroh::endpoint::Connection;
use iroh::protocol::{AcceptError, ProtocolHandler, Router};
use tokio::sync::{broadcast, mpsc, oneshot};
use tracing::{info, warn};

use crate::actor::{Daemon, Msg, error};
use crate::config::Config;

/// Handle to a running daemon. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Handle {
    /// This device.
    me: DeviceId,
    /// The actor's inbox.
    tx: mpsc::UnboundedSender<Msg>,
    /// Event fan-out.
    events: broadcast::Sender<Event>,
    /// Accept loop of the endpoint.
    router: Router,
}

impl Handle {
    /// This device's id.
    #[must_use]
    pub fn device(&self) -> DeviceId {
        self.me
    }

    /// The daemon's current address (for tests and diagnostics).
    #[must_use]
    pub fn addr(&self) -> EndpointAddr {
        self.router.endpoint().addr()
    }

    /// Handle one IPC request (except `Subscribe`, see [`subscribe`](Self::subscribe)).
    pub async fn request(&self, body: RequestBody) -> ResponseBody {
        let (tx, rx) = oneshot::channel();
        if self.tx.send(Msg::Request(body, tx)).is_err() {
            return error("the daemon is shutting down");
        }
        rx.await
            .unwrap_or_else(|_| error("the daemon dropped the request"))
    }

    /// Daemon events from now on.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// Release all held input, leave the session and stop.
    pub async fn shutdown(&self) {
        let (tx, rx) = oneshot::channel();
        if self.tx.send(Msg::Shutdown(tx)).is_ok() {
            let _ = rx.await;
        }
        if let Err(e) = self.router.shutdown().await {
            warn!("router shutdown: {e}");
        }
    }
}

/// Accepts `common-cursor/input/1` connections and hands them to the actor.
#[derive(Clone, Debug)]
struct InputHandler {
    /// The actor's inbox.
    tx: mpsc::UnboundedSender<Msg>,
    /// Our hello.
    hello: Hello,
}

impl ProtocolHandler for InputHandler {
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        let link = link::accept(conn, &self.hello)
            .await
            .map_err(|e| AcceptError::from_boxed(e.into()))?;
        let _ = self.tx.send(Msg::InConnected(link));
        Ok(())
    }
}

/// Start a daemon: bind the endpoint, start capture, spawn the actor.
///
/// `platform` is `None` when no backend works (the daemon can still host and relay sessions).
/// `overlay` receives ghost lists.
///
/// # Errors
/// Key file or endpoint errors.
pub async fn start(
    config: Config,
    platform: Option<Box<dyn Platform>>,
    overlay: Option<std::sync::mpsc::Sender<Vec<Ghost>>>,
) -> anyhow::Result<Handle> {
    let secret = cc_net::endpoint::load_or_create_key(&config.key_path)?;
    let ep = cc_net::endpoint::bind(&cc_net::endpoint::EndpointConfig {
        secret,
        relay: config.relay.clone(),
        bind: config.bind,
    })
    .await?;
    let me = cc_net::device_id(ep.id());
    let hello = Hello {
        proto: PROTO_VERSION,
        name: config.name.clone(),
        color: config
            .color
            .unwrap_or([me.0[0] | 0x40, me.0[1] | 0x40, me.0[2] | 0x40]),
    };
    info!(device = %me, name = %hello.name, "daemon starting");
    let lan = if config.mdns {
        Lan::start(&ep)
            .await
            .inspect_err(|e| warn!("LAN discovery unavailable: {e:#}"))
            .ok()
    } else {
        None
    };
    let (tx, rx) = mpsc::unbounded_channel();
    let (events, _) = broadcast::channel(256);
    let coord_slot = CoordSlot::default();
    let router = Router::builder(ep.clone())
        .accept(ALPN_COORD, coord_slot.clone())
        .accept(
            ALPN_INPUT,
            InputHandler {
                tx: tx.clone(),
                hello: hello.clone(),
            },
        )
        .spawn();

    let platform: Option<Arc<dyn Platform>> = platform.map(Arc::from);
    let monitors = if let Some(p) = &platform {
        info!(platform = p.name(), "platform backend");
        // Capture can wait for a human (portal dialog): never block startup or IPC on it.
        let (cp, ctx) = (p.clone(), tx.clone());
        tokio::spawn(async move {
            let capture = cp
                .capture()
                .await
                .inspect_err(|e| warn!("capture unavailable: {e:#}"))
                .ok();
            let _ = ctx.send(Msg::CaptureReady(capture));
        });
        p.monitors()
            .await
            .inspect_err(|e| warn!("reading monitors: {e:#}"))
            .unwrap_or_default()
    } else {
        warn!("no platform backend: this device can neither send nor receive input");
        Vec::new()
    };

    let daemon = Daemon {
        me,
        hello,
        permissions: crate::receiver::load_permissions(&config.state_dir),
        floor: Floor::new(me, Layout::default(), config.handoff_idle),
        config,
        ep,
        lan,
        coord_slot,
        hosting: None,
        tx: tx.clone(),
        events: events.clone(),
        platform,
        capture: None,
        inject: None,
        inject_failed: false,
        monitors,
        overlay,
        session: None,
        next_gen: 0,
        incoming: HashMap::new(),
        floor_owner: None,
        locked: false,
        control: HashMap::new(),
        next_control: 0,
        outgoing: HashMap::new(),
        target: None,
        chord: BTreeSet::new(),
        armed: None,
        paths: BTreeMap::new(),
    };
    tokio::spawn(daemon.run(rx));
    Ok(Handle {
        me,
        tx,
        events,
        router,
    })
}
