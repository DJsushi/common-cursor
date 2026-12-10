//! Helpers shared by the in-process multi-node tests: daemons with fake platforms, iroh with
//! relays disabled on loopback, `handoff_idle` = 50 ms. Every device has one 100×100 monitor.
#![allow(dead_code, unused_imports, clippy::unwrap_used, clippy::panic)] // each test binary uses a subset

pub(crate) use std::time::{Duration, Instant};

pub(crate) use cc_core::platform::CaptureEvent;
pub(crate) use cc_core::{DeviceId, Ghost, InputEvent, Point, Rect};
pub(crate) use cc_daemon::fake::{FakeControl, FakeLog, FakePlatform};
pub(crate) use cc_daemon::{Config, Handle, RelayConfig};
pub(crate) use cc_ipc::{
    ControlAnswer, Event, HostPolicy, JoinTarget, PermissionLevel, RequestBody, ResponseBody,
    Secret, Status,
};

/// How long any wait may take before the test fails.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(10);

/// One daemon with a fake platform.
pub(crate) struct Node {
    /// The daemon.
    pub(crate) h: Handle,
    /// Its fake platform.
    pub(crate) ctl: FakeControl,
    /// Ghost lists it sent to its overlay.
    pub(crate) ghosts: std::sync::mpsc::Receiver<Vec<Ghost>>,
    /// Key and state files.
    pub(crate) _dir: tempfile::TempDir,
}

impl Node {
    pub(crate) async fn new(name: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            name: name.into(),
            color: Some([1, 2, 3]),
            relay: RelayConfig::Disabled,
            bind: Some("127.0.0.1:0".parse().unwrap()),
            mdns: false,
            handoff_idle: Duration::from_millis(50),
            key_path: dir.path().join("device.key"),
            state_dir: dir.path().join("state"),
        };
        let (platform, ctl) = FakePlatform::new(vec![Rect::new(0.0, 0.0, 100.0, 100.0)]);
        let (tx, ghosts) = std::sync::mpsc::channel();
        let h = cc_daemon::start(config, Some(Box::new(platform)), Some(tx))
            .await
            .unwrap();
        Self {
            h,
            ctl,
            ghosts,
            _dir: dir,
        }
    }

    pub(crate) fn id(&self) -> DeviceId {
        self.h.device()
    }

    pub(crate) async fn req(&self, body: RequestBody) -> ResponseBody {
        self.h.request(body).await
    }

    pub(crate) async fn ok(&self, body: RequestBody) {
        assert_eq!(self.req(body).await, ResponseBody::Ok);
    }

    pub(crate) async fn status(&self) -> Status {
        match self.req(RequestBody::Status).await {
            ResponseBody::Status(s) => *s,
            other => panic!("{other:?}"),
        }
    }

    /// Poll the status until `pred` holds.
    pub(crate) async fn wait_status(&self, what: &str, pred: impl Fn(&Status) -> bool) -> Status {
        let start = Instant::now();
        loop {
            let s = self.status().await;
            if pred(&s) {
                return s;
            }
            assert!(
                start.elapsed() < TIMEOUT,
                "timed out waiting for {what}: {s:#?}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Poll the fake platform log until `pred` holds.
    pub(crate) async fn wait_log(&self, what: &str, pred: impl Fn(&FakeLog) -> bool) -> FakeLog {
        let start = Instant::now();
        loop {
            let l = self.ctl.log();
            if pred(&l) {
                return l;
            }
            assert!(
                start.elapsed() < TIMEOUT,
                "timed out waiting for {what}: {l:#?}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    pub(crate) fn capture(&self, ev: CaptureEvent) {
        self.ctl.capture.send(ev).unwrap();
    }

    pub(crate) fn input(&self, ev: InputEvent) {
        self.capture(CaptureEvent::Input(ev));
    }

    pub(crate) async fn host(&self, policy: HostPolicy) {
        self.ok(RequestBody::Host {
            name: "office".into(),
            policy,
        })
        .await;
        self.wait_status("hosting", |s| s.session.is_some()).await;
    }

    pub(crate) async fn invite(&self) -> String {
        match self.req(RequestBody::Invite).await {
            ResponseBody::Ticket { ticket } => ticket,
            other => panic!("{other:?}"),
        }
    }

    pub(crate) async fn join(&self, ticket: &str, password: Option<&str>) -> ResponseBody {
        self.req(RequestBody::Join {
            target: JoinTarget::Ticket {
                ticket: ticket.into(),
            },
            password: password.map(|p| Secret(p.into())),
        })
        .await
    }

    pub(crate) async fn permit(&self, other: &Node, level: PermissionLevel) {
        self.ok(RequestBody::SetPermission {
            device: other.id(),
            level,
        })
        .await;
    }
}

pub(crate) fn key(code: u32, pressed: bool) -> InputEvent {
    InputEvent::Key { code, pressed }
}

pub(crate) fn motion(dx: f64, dy: f64) -> InputEvent {
    InputEvent::Motion { dx, dy }
}

pub(crate) fn tickets() -> HostPolicy {
    HostPolicy {
        tickets: true,
        ..HostPolicy::default()
    }
}

/// Number of online members `n` sees.
pub(crate) fn online(s: &Status) -> usize {
    s.session
        .as_ref()
        .map_or(0, |s| s.members.iter().filter(|m| m.online).count())
}

/// `n` daemons in one session hosted by the first, laid out left to right, every one allowing
/// every other to control it.
pub(crate) async fn session(n: usize) -> Vec<Node> {
    let mut nodes = Vec::new();
    for name in ["alice", "bob", "carol"].iter().take(n) {
        nodes.push(Node::new(name).await);
    }
    nodes[0].host(tickets()).await;
    for i in 1..n {
        let t = nodes[0].invite().await;
        assert_eq!(nodes[i].join(&t, None).await, ResponseBody::Ok);
        // Join one at a time so the layout order is deterministic.
        for node in &nodes[..=i] {
            node.wait_status("members", |s| online(s) == i + 1).await;
        }
    }
    for a in &nodes {
        for b in &nodes {
            if a.id() != b.id() {
                a.permit(b, PermissionLevel::Always).await;
            }
        }
    }
    nodes
}

/// An in-process `common-cursor-server` on loopback, relays disabled.
pub(crate) struct Srv {
    /// The server.
    pub(crate) s: cc_server::Server,
    /// Its state directory.
    _dir: tempfile::TempDir,
}

impl Srv {
    /// Start a server; `allow` = `Some(devices)` makes it private.
    pub(crate) async fn new(allow: Option<Vec<DeviceId>>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut config = cc_server::Config::from_toml(&format!(
            "state_dir = '{}'\nrelay = \"disabled\"\nbind = \"127.0.0.1:0\"",
            dir.path().display()
        ))
        .unwrap();
        if let Some(allow) = allow {
            config.mode = cc_server::Mode::Private;
            config.allow = allow;
        }
        Self {
            s: cc_server::start(&config).await.unwrap(),
            _dir: dir,
        }
    }
}

impl Node {
    /// Create session "office" on `srv` with `policy`.
    pub(crate) async fn create(&self, srv: &Srv, policy: HostPolicy) -> ResponseBody {
        self.req(RequestBody::CreateOnServer {
            server: srv.s.ticket(),
            name: "office".into(),
            policy,
        })
        .await
    }

    /// The canvas origin of `device` in this node's status.
    pub(crate) async fn origin_of(&self, device: DeviceId) -> Option<Point> {
        let s = self.status().await.session?;
        s.layout.screens(device).map(|d| d.origin)
    }

    /// Wait until this node sees `device` at `at`.
    pub(crate) async fn wait_origin(&self, device: DeviceId, at: Point) {
        self.wait_status("origin", |s| {
            s.session
                .as_ref()
                .and_then(|s| s.layout.screens(device))
                .is_some_and(|d| d.origin == at)
        })
        .await;
    }
}
