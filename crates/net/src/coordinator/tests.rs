//! Coordinator tests over in-process links (the same serving code as remote links).

use super::*;
use cc_core::session::{JoinAuth, JoinPolicy};
use cc_core::{Point, Rect};
use iroh::SecretKey;

/// Device with key bytes `n` (a valid key, so it converts to an iroh id).
fn dev(n: u8) -> (DeviceId, EndpointAddr) {
    let id = SecretKey::from_bytes(&[n; 32]).public();
    (crate::device_id(id), EndpointAddr::new(id))
}

fn hello(name: &str) -> Hello {
    Hello {
        proto: crate::wire::PROTO_VERSION,
        name: name.into(),
        color: [1, 2, 3],
    }
}

/// Next message, skipping nothing.
async fn next(l: &mut Link<FromCoord, ToCoord>) -> FromCoord {
    tokio::time::timeout(std::time::Duration::from_secs(2), l.rx.recv())
        .await
        .unwrap()
        .unwrap()
}

fn monitor() -> Vec<Rect> {
    vec![Rect::new(0.0, 0.0, 100.0, 100.0)]
}

#[tokio::test]
async fn host_joins_then_approved_member_is_welcomed_and_persisted() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("s.json");
    let (host, host_addr) = dev(1);
    let (bob, bob_addr) = dev(2);
    let policy = JoinPolicy {
        approval: true,
        ..JoinPolicy::default()
    };
    let state = SessionState::new(SessionId([5; 16]), "office".into(), policy, host);
    let c = Coordinator::new(state, Some(file.clone()), hello("host"), None, None);

    let mut h = c.connect_local(host, hello("host"));
    h.tx.send(ToCoord::Monitors(monitor())).unwrap();
    h.tx.send(ToCoord::Join {
        session: SessionId([5; 16]),
        auth: JoinAuth::None,
        addr: host_addr,
    })
    .unwrap();
    assert!(matches!(next(&mut h).await, FromCoord::Welcome { .. }));

    // A second member over an in-process link (same code path as a remote one).
    let (mut b, coord_side) = Link::pair((bob, hello("bob")), (host, hello("host")));
    tokio::spawn(Arc::clone(&c).serve(coord_side));
    b.tx.send(ToCoord::Monitors(monitor())).unwrap();
    b.tx.send(ToCoord::Join {
        session: SessionId([5; 16]),
        auth: JoinAuth::None,
        addr: bob_addr.clone(),
    })
    .unwrap();
    assert_eq!(next(&mut b).await, FromCoord::Pending);
    // The owner hears about the request on its own link.
    let req = loop {
        if let FromCoord::JoinRequest(r) = next(&mut h).await {
            break r;
        }
    };
    assert_eq!(req.device, bob);
    c.approve(req.id).unwrap();
    assert!(matches!(next(&mut b).await, FromCoord::Welcome { members, .. } if members.len() == 2));

    // Bob moves himself; the host sees the layout and bob's address.
    let mut saw_peer = false;
    loop {
        match next(&mut h).await {
            FromCoord::Peers(p) => saw_peer |= p.contains(&bob_addr),
            FromCoord::Layout(l) if l.screens(bob).is_some() => {
                b.tx.send(ToCoord::MoveDevice {
                    base_version: l.version,
                    device: bob,
                    origin: Point::new(0.0, 100.0),
                })
                .unwrap();
                break;
            }
            _ => {}
        }
    }
    loop {
        match next(&mut h).await {
            FromCoord::Peers(p) => saw_peer |= p.contains(&bob_addr),
            FromCoord::Layout(l) if l.screens(bob).unwrap().origin == Point::new(0.0, 100.0) => {
                break;
            }
            _ => {}
        }
    }
    assert!(saw_peer);

    // A stale edit is answered with the current layout.
    b.tx.send(ToCoord::MoveDevice {
        base_version: 0,
        device: bob,
        origin: Point::new(500.0, 0.0),
    })
    .unwrap();
    loop {
        if let FromCoord::Layout(l) = next(&mut b).await
            && l.screens(bob).unwrap().origin == Point::new(0.0, 100.0)
        {
            break;
        }
    }

    // Bob drops: offline, slot kept, persisted.
    drop(b);
    loop {
        if let FromCoord::Members(m) = next(&mut h).await
            && m.iter().any(|m| m.device == bob && !m.online)
        {
            break;
        }
    }
    let loaded = load_session(&file).unwrap();
    assert!(loaded.is_trusted(bob));
    assert!(loaded.layout().screens(bob).is_some());
    assert!(loaded.members().iter().all(|m| !m.online));
}

#[tokio::test]
async fn wrong_session_and_unknown_device_are_rejected() {
    let (host, _) = dev(1);
    let (eve, eve_addr) = dev(3);
    let state = SessionState::new(
        SessionId([5; 16]),
        "office".into(),
        JoinPolicy::default(),
        host,
    );
    let c = Coordinator::new(state, None, hello("host"), None, None);
    for session in [SessionId([6; 16]), SessionId([5; 16])] {
        let (mut e, coord_side) = Link::pair((eve, hello("eve")), (host, hello("host")));
        tokio::spawn(Arc::clone(&c).serve(coord_side));
        e.tx.send(ToCoord::Join {
            session,
            auth: JoinAuth::None,
            addr: eve_addr.clone(),
        })
        .unwrap();
        assert!(matches!(
            next(&mut e).await,
            FromCoord::Rejected {
                reason: RejectReason::NotAllowed
            }
        ));
        assert!(e.rx.recv().await.is_none(), "link closes after Rejected");
    }
}

/// A member link to `c` that has sent `Monitors` and `Join` (no credentials).
fn dial(
    c: &Arc<Coordinator>,
    (me, addr): (DeviceId, EndpointAddr),
    name: &str,
) -> Link<FromCoord, ToCoord> {
    let (l, coord_side) = Link::pair((me, hello(name)), (dev(1).0, hello("host")));
    tokio::spawn(Arc::clone(c).serve(coord_side));
    l.tx.send(ToCoord::Monitors(monitor())).unwrap();
    l.tx.send(ToCoord::Join {
        session: SessionId([5; 16]),
        auth: JoinAuth::None,
        addr,
    })
    .unwrap();
    l
}

/// Skip messages until `pred` matches one.
async fn until(l: &mut Link<FromCoord, ToCoord>, pred: impl Fn(&FromCoord) -> bool) -> FromCoord {
    loop {
        let m = next(l).await;
        if pred(&m) {
            return m;
        }
    }
}

#[tokio::test]
async fn owner_decides_members_share_presets_and_close_ends_the_session() {
    let (host, _) = dev(1);
    let (bob, _) = dev(2);
    let policy = JoinPolicy {
        approval: true,
        ..JoinPolicy::default()
    };
    let state = SessionState::new(SessionId([5; 16]), "office".into(), policy, host);
    let c = Coordinator::new(state, None, hello("host"), None, None);
    let mut h = dial(&c, dev(1), "host");
    assert!(matches!(
        next(&mut h).await,
        FromCoord::Welcome { owner: true, .. }
    ));

    // The owner approves bob over its link; bob is no owner.
    let mut b = dial(&c, dev(2), "bob");
    assert_eq!(next(&mut b).await, FromCoord::Pending);
    let FromCoord::JoinRequest(req) =
        until(&mut h, |m| matches!(m, FromCoord::JoinRequest(_))).await
    else {
        unreachable!()
    };
    h.tx.send(ToCoord::Decide {
        request: req.id,
        approve: true,
    })
    .unwrap();
    let FromCoord::Welcome {
        owner: false,
        layout: start,
        ..
    } = next(&mut b).await
    else {
        panic!("no welcome")
    };

    // Owner-only requests from bob are refused.
    for msg in [
        ToCoord::Invite,
        ToCoord::Decide {
            request: 0,
            approve: true,
        },
    ] {
        b.tx.send(msg).unwrap();
        until(&mut b, |m| matches!(m, FromCoord::Error { .. })).await;
    }

    // Bob saves a preset, moves away, applies it: everyone sees the names and the layout.
    let home = start.screens(bob).unwrap().origin;
    b.tx.send(ToCoord::SavePreset {
        name: "desk".into(),
    })
    .unwrap();
    until(&mut h, |m| *m == FromCoord::Presets(vec!["desk".into()])).await;
    b.tx.send(ToCoord::MoveDevice {
        base_version: start.version,
        device: bob,
        origin: Point::new(0.0, 500.0),
    })
    .unwrap();
    b.tx.send(ToCoord::ApplyPreset {
        name: "nope".into(),
    })
    .unwrap();
    until(&mut b, |m| matches!(m, FromCoord::Error { .. })).await;
    b.tx.send(ToCoord::ApplyPreset {
        name: "desk".into(),
    })
    .unwrap();
    until(&mut h, |m| {
        matches!(m, FromCoord::Layout(l) if l.version > start.version + 1 && l.screens(bob).unwrap().origin == home)
    })
    .await;

    c.close();
    until(&mut h, |m| *m == FromCoord::Closed).await;
    until(&mut b, |m| *m == FromCoord::Closed).await;
    assert!(b.rx.recv().await.is_none(), "link closes after Closed");
}

#[tokio::test]
async fn embedded_host_owns_old_sessions_and_refuses_create() {
    let (host, host_addr) = dev(1);
    let state = SessionState::new(
        SessionId([5; 16]),
        "office".into(),
        JoinPolicy::default(),
        host,
    );
    // A session file from before M3 has no owners.
    let mut json = serde_json::to_value(&state).unwrap();
    json.as_object_mut().unwrap().remove("owners");
    let old: SessionState = serde_json::from_value(json).unwrap();
    assert!(!old.is_owner(host));
    let c = Coordinator::new(old, None, hello("host"), None, Some(host));
    let mut h = dial(&c, (host, host_addr.clone()), "host");
    assert!(matches!(
        next(&mut h).await,
        FromCoord::Welcome { owner: true, .. }
    ));

    let (l, coord_side) = Link::pair((dev(2).0, hello("bob")), (host, hello("host")));
    tokio::spawn(Arc::clone(&c).serve(coord_side));
    let mut l: Link<FromCoord, ToCoord> = l;
    l.tx.send(ToCoord::Create {
        name: "mine".into(),
        policy: crate::wire::NewPolicy::default(),
        addr: host_addr,
    })
    .unwrap();
    assert_eq!(
        next(&mut l).await,
        FromCoord::Rejected {
            reason: RejectReason::NotAllowed
        }
    );
}

#[test]
fn new_policy_debug_hides_the_password() {
    let p = crate::wire::NewPolicy {
        password: Some("hunter2".into()),
        ..Default::default()
    };
    assert!(!format!("{p:?}").contains("hunter2"));
}
