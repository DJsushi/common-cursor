//! In-process multi-node tests (PLAN.md §12.2): several daemons in one process, fake
//! platforms, iroh with relays disabled on loopback, `handoff_idle` = 50 ms.
//!
//! Every device has one 100×100 monitor. Devices join in order, so `place_new` lays them out
//! left to right: A at x 0, B at x 100, C at x 200.

#![allow(clippy::unwrap_used, clippy::panic)] // test helpers outside #[test] fns

use std::time::{Duration, Instant};

use cc_core::platform::CaptureEvent;
use cc_core::{DeviceId, Ghost, InputEvent, Point, Rect};
use cc_daemon::fake::{FakeControl, FakeLog, FakePlatform};
use cc_daemon::{Config, Handle, RelayConfig};
use cc_ipc::{
    ControlAnswer, Event, HostPolicy, JoinTarget, PermissionLevel, RequestBody, ResponseBody,
    Secret, Status,
};

/// How long any wait may take before the test fails.
const TIMEOUT: Duration = Duration::from_secs(10);

/// One daemon with a fake platform.
struct Node {
    /// The daemon.
    h: Handle,
    /// Its fake platform.
    ctl: FakeControl,
    /// Ghost lists it sent to its overlay.
    ghosts: std::sync::mpsc::Receiver<Vec<Ghost>>,
    /// Key and state files.
    _dir: tempfile::TempDir,
}

impl Node {
    async fn new(name: &str) -> Self {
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

    fn id(&self) -> DeviceId {
        self.h.device()
    }

    async fn req(&self, body: RequestBody) -> ResponseBody {
        self.h.request(body).await
    }

    async fn ok(&self, body: RequestBody) {
        assert_eq!(self.req(body).await, ResponseBody::Ok);
    }

    async fn status(&self) -> Status {
        match self.req(RequestBody::Status).await {
            ResponseBody::Status(s) => *s,
            other => panic!("{other:?}"),
        }
    }

    /// Poll the status until `pred` holds.
    async fn wait_status(&self, what: &str, pred: impl Fn(&Status) -> bool) -> Status {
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
    async fn wait_log(&self, what: &str, pred: impl Fn(&FakeLog) -> bool) -> FakeLog {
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

    fn capture(&self, ev: CaptureEvent) {
        self.ctl.capture.send(ev).unwrap();
    }

    fn input(&self, ev: InputEvent) {
        self.capture(CaptureEvent::Input(ev));
    }

    async fn host(&self, policy: HostPolicy) {
        self.ok(RequestBody::Host {
            name: "office".into(),
            policy,
        })
        .await;
        self.wait_status("hosting", |s| s.session.is_some()).await;
    }

    async fn invite(&self) -> String {
        match self.req(RequestBody::Invite).await {
            ResponseBody::Ticket { ticket } => ticket,
            other => panic!("{other:?}"),
        }
    }

    async fn join(&self, ticket: &str, password: Option<&str>) -> ResponseBody {
        self.req(RequestBody::Join {
            target: JoinTarget::Ticket {
                ticket: ticket.into(),
            },
            password: password.map(|p| Secret(p.into())),
        })
        .await
    }

    async fn permit(&self, other: &Node, level: PermissionLevel) {
        self.ok(RequestBody::SetPermission {
            device: other.id(),
            level,
        })
        .await;
    }
}

fn key(code: u32, pressed: bool) -> InputEvent {
    InputEvent::Key { code, pressed }
}

fn motion(dx: f64, dy: f64) -> InputEvent {
    InputEvent::Motion { dx, dy }
}

fn tickets() -> HostPolicy {
    HostPolicy {
        tickets: true,
        ..HostPolicy::default()
    }
}

/// Number of online members `n` sees.
fn online(s: &Status) -> usize {
    s.session
        .as_ref()
        .map_or(0, |s| s.members.iter().filter(|m| m.online).count())
}

/// `n` daemons in one session hosted by the first, laid out left to right, every one allowing
/// every other to control it.
async fn session(n: usize) -> Vec<Node> {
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

/// `from` pushes its cursor out of its right edge (onto the next device).
fn push_right(from: &Node) {
    from.capture(CaptureEvent::Activated {
        at: Point::new(100.0, 50.0),
    });
}

/// `from` takes the floor of the receiver it captured into and presses + releases key 30.
async fn drive(from: &Node, to: &Node) {
    push_right(from);
    from.input(motion(1.0, 0.0));
    from.input(key(30, true));
    from.input(key(30, false));
    to.wait_log("key 30 tap", |l| l.injected.contains(&key(30, false)))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn host_and_join_by_ticket_without_lan() {
    let nodes = session(2).await;
    let (a, b) = (&nodes[0], &nodes[1]);
    let s = b.status().await;
    let session = s.session.unwrap();
    assert!(!session.hosting);
    assert_eq!(session.name, "office");
    assert_eq!(
        session.layout.screens(b.id()).unwrap().origin,
        Point::new(100.0, 0.0)
    );
    assert!(a.status().await.session.unwrap().hosting);
    // Both arm the barrier between them.
    a.wait_log("A barrier", |l| l.barriers.len() == 1).await;
    b.wait_log("B barrier", |l| l.barriers.len() == 1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn approval_flow() {
    let (a, b, c) = (
        Node::new("alice").await,
        Node::new("bob").await,
        Node::new("carol").await,
    );
    let mut events = a.h.subscribe();
    a.host(HostPolicy {
        approval: true,
        ..HostPolicy::default()
    })
    .await;
    let t = a.invite().await;
    // Pending: the join is answered, but bob is not in yet.
    assert_eq!(b.join(&t, None).await, ResponseBody::Ok);
    assert!(b.status().await.session.is_none());
    let req = loop {
        if let Event::JoinRequest(r) = events.recv().await.unwrap() {
            break r;
        }
    };
    assert_eq!(req.device, b.id());
    let ResponseBody::JoinRequests { requests } = a.req(RequestBody::JoinRequests).await else {
        panic!()
    };
    assert_eq!(requests.len(), 1);
    a.ok(RequestBody::ApproveJoin { id: req.id }).await;
    b.wait_status("bob joined", |s| online(s) == 2).await;

    // Carol is denied.
    assert_eq!(c.join(&t, None).await, ResponseBody::Ok);
    let ResponseBody::JoinRequests { requests } = a.req(RequestBody::JoinRequests).await else {
        panic!()
    };
    let id = requests.iter().find(|r| r.device == c.id()).unwrap().id;
    a.ok(RequestBody::DenyJoin { id }).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(c.status().await.session.is_none());
    assert_eq!(online(&a.status().await), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn password_flow() {
    let (a, b) = (Node::new("alice").await, Node::new("bob").await);
    a.host(HostPolicy {
        password: Some(Secret("hunter2".into())),
        ..HostPolicy::default()
    })
    .await;
    let t = a.invite().await;
    assert!(matches!(
        b.join(&t, Some("wrong")).await,
        ResponseBody::Error { .. }
    ));
    assert!(b.status().await.session.is_none());
    assert_eq!(b.join(&t, Some("hunter2")).await, ResponseBody::Ok);
    b.wait_status("joined", |s| online(s) == 2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_device_is_rejected() {
    let (a, b) = (Node::new("alice").await, Node::new("bob").await);
    a.host(HostPolicy::default()).await;
    let t = a.invite().await;
    assert!(matches!(b.join(&t, None).await, ResponseBody::Error { .. }));
    assert!(b.status().await.session.is_none());
    assert_eq!(online(&a.status().await), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn non_member_input_is_never_injected() {
    let nodes = session(2).await;
    let (a, b) = (&nodes[0], &nodes[1]);
    // Eve is not a member but knows A's address and dials the input protocol directly.
    let ep = cc_net::endpoint::bind(&cc_net::endpoint::EndpointConfig {
        secret: [42; 32],
        relay: RelayConfig::Disabled,
        bind: Some("127.0.0.1:0".parse().unwrap()),
    })
    .await
    .unwrap();
    let hello = cc_net::wire::Hello {
        proto: cc_net::wire::PROTO_VERSION,
        name: "eve".into(),
        color: [0; 3],
    };
    let mut link: cc_net::link::Link<cc_net::wire::ToSender, cc_net::wire::ToReceiver> =
        cc_net::link::connect(&ep, a.h.addr(), cc_net::ALPN_INPUT, &hello)
            .await
            .unwrap();
    link.tx
        .send(cc_net::wire::ToReceiver::Enter {
            at: Point::new(50.0, 50.0),
        })
        .unwrap();
    link.tx
        .send(cc_net::wire::ToReceiver::Input(key(30, true)))
        .unwrap();
    let closed = tokio::time::timeout(TIMEOUT, link.rx.recv()).await.unwrap();
    assert_eq!(closed, None, "A closes the link");
    assert_eq!(a.ctl.log().injected, vec![]);
    let _ = b;
}

#[tokio::test(flavor = "multi_thread")]
async fn layout_move_is_mirrored_to_all_members() {
    let nodes = session(3).await;
    let c = &nodes[2];
    // Bob moves carol below alice.
    nodes[1]
        .ok(RequestBody::MoveDevice {
            device: c.id(),
            origin: Point::new(0.0, 100.0),
        })
        .await;
    for n in &nodes {
        n.wait_status("moved", |s| {
            s.session
                .as_ref()
                .is_some_and(|s| s.layout.screens(c.id()).unwrap().origin == Point::new(0.0, 100.0))
        })
        .await;
    }
    // Alice now has a barrier at the bottom too.
    nodes[0]
        .wait_log("two barriers", |l| l.barriers.len() == 2)
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_drives_b() {
    let nodes = session(2).await;
    let (a, b) = (&nodes[0], &nodes[1]);
    b.wait_log("B armed", |l| !l.barriers.is_empty()).await;
    drive(a, b).await;
    let l = b.ctl.log();
    // Entered at B's left edge, moved 1 px, took the floor with a warp there.
    assert_eq!(l.warps, vec![Point::new(2.0, 50.0)]);
    assert_eq!(l.injected, vec![key(30, true), key(30, false)]);
    // B disarms while driven; A learns it owns B's floor.
    assert_eq!(l.barriers, vec![]);
    let s = b.status().await;
    assert_eq!(s.floor_owner, Some(a.id()));
}

#[tokio::test(flavor = "multi_thread")]
async fn input_waits_for_a_slow_injector_without_blocking_the_daemon() {
    let nodes = session(2).await;
    let (a, b) = (&nodes[0], &nodes[1]);
    b.wait_log("B armed", |l| !l.barriers.is_empty()).await;
    // As if B's Remote Control dialog were open.
    b.ctl.set_inject_open(false);
    push_right(a);
    a.input(motion(1.0, 0.0));
    a.input(key(30, true));
    a.input(key(30, false));
    // B keeps answering IPC and runs floor control while the injector is pending.
    b.wait_status("A owns B's floor", |s| s.floor_owner == Some(a.id()))
        .await;
    assert_eq!(b.ctl.log().injected, vec![]);
    b.ctl.set_inject_open(true);
    b.wait_log("key 30 tap", |l| l.injected.contains(&key(30, false)))
        .await;
    let l = b.ctl.log();
    assert_eq!(l.warps, vec![Point::new(2.0, 50.0)]);
    assert_eq!(l.injected, vec![key(30, true), key(30, false)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn c_is_a_ghost_on_b_while_a_drives() {
    let nodes = session(3).await;
    let (a, b, c) = (&nodes[0], &nodes[1], &nodes[2]);
    drive(a, b).await;
    a.input(key(31, true)); // A holds a key: no handoff.
    b.wait_log("A holds 31", |l| l.injected.contains(&key(31, true)))
        .await;
    // Carol comes in from the right.
    c.capture(CaptureEvent::Activated {
        at: Point::new(-1.0, 50.0),
    });
    c.input(motion(-10.0, 0.0));
    let start = Instant::now();
    loop {
        let g = b.ghosts.recv_timeout(TIMEOUT).unwrap();
        if g.iter()
            .any(|g| g.id == c.id() && g.name == "carol" && g.at.x < 98.0)
        {
            break;
        }
        assert!(start.elapsed() < TIMEOUT);
    }
    assert_eq!(b.status().await.floor_owner, Some(a.id()));
}

#[tokio::test(flavor = "multi_thread")]
async fn idle_handoff_warps_to_the_new_owner() {
    let nodes = session(3).await;
    let (a, b, c) = (&nodes[0], &nodes[1], &nodes[2]);
    drive(a, b).await;
    c.capture(CaptureEvent::Activated {
        at: Point::new(-1.0, 50.0),
    });
    tokio::time::sleep(Duration::from_millis(100)).await; // A idle > 50 ms, holds nothing
    c.input(key(32, true));
    let l = b
        .wait_log("C's key", |l| l.injected.contains(&key(32, true)))
        .await;
    assert_eq!(l.warps.len(), 2, "{l:?}");
    assert!(l.warps[1].x > 90.0, "warp to carol's position: {l:?}");
    b.wait_status("owner C", |s| s.floor_owner == Some(c.id()))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn held_key_blocks_handoff() {
    let nodes = session(3).await;
    let (a, b, c) = (&nodes[0], &nodes[1], &nodes[2]);
    drive(a, b).await;
    a.input(key(31, true));
    b.wait_log("A holds 31", |l| l.injected.contains(&key(31, true)))
        .await;
    c.capture(CaptureEvent::Activated {
        at: Point::new(-1.0, 50.0),
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    c.input(key(32, true));
    c.input(motion(-1.0, 0.0));
    // The ghost list after carol's motion proves her events arrived.
    loop {
        let g = b.ghosts.recv_timeout(TIMEOUT).unwrap();
        if g.iter().any(|g| g.id == c.id() && g.at.x < 99.0) {
            break;
        }
    }
    assert!(!b.ctl.log().injected.contains(&key(32, true)));
    assert_eq!(b.status().await.floor_owner, Some(a.id()));
}

#[tokio::test(flavor = "multi_thread")]
async fn chained_hop_a_to_b_to_c() {
    let nodes = session(3).await;
    let (a, b, c) = (&nodes[0], &nodes[1], &nodes[2]);
    push_right(a);
    a.input(motion(150.0, 0.0)); // through B and out of its right edge
    // A's cursor shows up on C as a ghost (entered, not owner yet).
    loop {
        let g = c.ghosts.recv_timeout(TIMEOUT).unwrap();
        if g.iter().any(|g| g.id == a.id()) {
            break;
        }
    }
    a.input(key(30, true));
    let l = c
        .wait_log("key on C", |l| l.injected.contains(&key(30, true)))
        .await;
    assert!(l.warps[0].x < 60.0, "{l:?}");
    assert_eq!(b.ctl.log().injected, vec![]);
    assert_eq!(b.status().await.floor_owner, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn return_home_releases_capture_at_the_right_point() {
    let nodes = session(2).await;
    let (a, b) = (&nodes[0], &nodes[1]);
    drive(a, b).await; // A's cursor on B at (2, 50)
    a.input(motion(-12.0, 0.0)); // B-local x = -10 → canvas 90 → A at (89, 50)
    let l = a.wait_log("released", |l| !l.releases.is_empty()).await;
    let at = l.releases[0].unwrap();
    assert!(
        (at.x - 89.0).abs() < 1.5 && (at.y - 50.0).abs() < f64::EPSILON,
        "{at:?}"
    );
    b.wait_status("floor free", |s| s.floor_owner.is_none())
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn never_permission_is_denied() {
    let nodes = session(2).await;
    let (a, b) = (&nodes[0], &nodes[1]);
    b.permit(a, PermissionLevel::Never).await;
    push_right(a);
    a.wait_log("released", |l| l.releases == vec![None]).await;
    a.input(key(30, true));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(b.ctl.log().injected, vec![]);
}

#[tokio::test(flavor = "multi_thread")]
async fn ask_permission_is_answered_by_a_client() {
    let nodes = session(2).await;
    let (a, b) = (&nodes[0], &nodes[1]);
    b.permit(a, PermissionLevel::Ask).await;
    let mut events = b.h.subscribe();
    push_right(a);
    let request = loop {
        if let Event::ControlRequest {
            request, device, ..
        } = events.recv().await.unwrap()
        {
            assert_eq!(device, a.id());
            break request;
        }
    };
    b.ok(RequestBody::AnswerControl {
        request,
        answer: ControlAnswer::AllowOnce,
    })
    .await;
    a.input(key(30, true));
    b.wait_log("key", |l| l.injected.contains(&key(30, true)))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lock_kicks_the_owner_and_releases_its_keys() {
    let nodes = session(2).await;
    let (a, b) = (&nodes[0], &nodes[1]);
    drive(a, b).await;
    a.input(key(31, true));
    b.wait_log("held", |l| l.injected.contains(&key(31, true)))
        .await;
    b.ok(RequestBody::Lock { locked: true }).await;
    let l = b.ctl.log();
    assert_eq!(l.injected.last(), Some(&key(31, false)));
    a.wait_log("A released", |l| l.releases == vec![None]).await;
    assert!(b.status().await.locked);
    // Still denied while locked.
    push_right(a);
    a.wait_log("denied again", |l| l.releases.len() == 2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn disconnect_releases_keys() {
    let nodes = session(2).await;
    let (a, b) = (&nodes[0], &nodes[1]);
    drive(a, b).await;
    a.input(key(31, true));
    b.wait_log("held", |l| l.injected.contains(&key(31, true)))
        .await;
    a.h.shutdown().await;
    b.wait_log("released", |l| l.injected.last() == Some(&key(31, false)))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn emergency_chord_releases_without_forwarding() {
    let nodes = session(2).await;
    let (a, b) = (&nodes[0], &nodes[1]);
    drive(a, b).await;
    for code in cc_daemon::EMERGENCY_CHORD {
        a.input(key(code, true));
    }
    a.wait_log("released", |l| l.releases == vec![None]).await;
    // B releases the three forwarded modifiers when A drops the link; the 4th never arrives.
    let [c0, c1, c2, c3] = cc_daemon::EMERGENCY_CHORD;
    let l = b
        .wait_log("modifiers released", |l| {
            [c0, c1, c2]
                .iter()
                .all(|&c| l.injected.contains(&key(c, false)))
        })
        .await;
    assert!(!l.injected.contains(&key(c3, true)), "{l:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn closed_session_is_not_rejoined() {
    let nodes = session(2).await;
    let (a, b) = (&nodes[0], &nodes[1]);
    a.ok(RequestBody::StopHosting).await;
    b.wait_status("closed", |s| s.session.is_none()).await;
    // Not even a rejoin loop is left: B is out of the session.
    assert!(matches!(
        b.req(RequestBody::LeaveSession).await,
        ResponseBody::Error { .. }
    ));
    // Hosting the same name again resumes the persisted session, but B does not come back.
    a.host(tickets()).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(online(&a.status().await), 1);
}
