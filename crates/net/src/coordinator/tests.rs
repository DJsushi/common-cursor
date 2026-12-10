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
        proto: 1,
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
    let c = Coordinator::new(state, Some(file.clone()), hello("host"));
    let mut requests = c.subscribe_requests();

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
    let req = requests.recv().await.unwrap();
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
    let c = Coordinator::new(state, None, hello("host"));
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
