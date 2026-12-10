//! Daemons with an in-process `common-cursor-server` (PLAN.md §16.3): create, join, remote
//! approval, private mode, presets and remembered layouts.

#![allow(clippy::unwrap_used, clippy::panic)] // test helpers outside #[test] fns

mod common;

use common::*;

/// `a` creates "office" on `srv` with `policy`; `others` join by ticket, one at a time.
async fn on_server(srv: &Srv, a: &Node, policy: HostPolicy, others: &[&Node]) {
    assert_eq!(a.create(srv, policy).await, ResponseBody::Ok);
    for (i, n) in others.iter().enumerate() {
        let t = a.invite().await;
        assert_eq!(n.join(&t, None).await, ResponseBody::Ok);
        a.wait_status("members", |s| online(s) == i + 2).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn create_then_join_by_ticket_and_only_the_owner_invites() {
    let srv = Srv::new(None).await;
    let (a, b) = (Node::new("alice").await, Node::new("bob").await);
    on_server(&srv, &a, tickets(), &[&b]).await;
    let sa = a.status().await.session.unwrap();
    assert!(sa.owner && !sa.hosting);
    assert_eq!(sa.name, "office");
    let sb = b
        .wait_status("bob joined", |s| online(s) == 2)
        .await
        .session
        .unwrap();
    assert!(!sb.owner);
    assert_eq!(sb.id, sa.id);
    for req in [
        RequestBody::Invite,
        RequestBody::JoinRequests,
        RequestBody::ApproveJoin { id: 0 },
    ] {
        assert!(matches!(b.req(req).await, ResponseBody::Error { .. }));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn owner_approves_and_denies_remotely() {
    let srv = Srv::new(None).await;
    let (a, b, c) = (
        Node::new("alice").await,
        Node::new("bob").await,
        Node::new("carol").await,
    );
    let mut events = a.h.subscribe();
    let approval = HostPolicy {
        approval: true,
        ..HostPolicy::default()
    };
    assert_eq!(a.create(&srv, approval).await, ResponseBody::Ok);
    let t = a.invite().await;
    assert_eq!(b.join(&t, None).await, ResponseBody::Ok);
    let req = loop {
        if let Event::JoinRequest(r) = events.recv().await.unwrap() {
            break r;
        }
    };
    assert_eq!(req.device, b.id());
    let ResponseBody::JoinRequests { requests } = a.req(RequestBody::JoinRequests).await else {
        panic!()
    };
    assert_eq!(requests, vec![req.clone()]);
    a.ok(RequestBody::ApproveJoin { id: req.id }).await;
    b.wait_status("bob joined", |s| online(s) == 2).await;

    assert_eq!(c.join(&t, None).await, ResponseBody::Ok);
    let req = loop {
        if let Event::JoinRequest(r) = events.recv().await.unwrap() {
            break r;
        }
    };
    a.ok(RequestBody::DenyJoin { id: req.id }).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(c.status().await.session.is_none());
    assert!(matches!(
        c.req(RequestBody::LeaveSession).await,
        ResponseBody::Error { .. }
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn private_mode_refuses_unknown_devices() {
    let (a, b) = (Node::new("alice").await, Node::new("bob").await);
    let srv = Srv::new(Some(vec![a.id()])).await;
    on_server(&srv, &a, tickets(), &[]).await;
    assert!(matches!(
        b.create(&srv, tickets()).await,
        ResponseBody::Error { .. }
    ));
    let t = a.invite().await;
    assert!(matches!(b.join(&t, None).await, ResponseBody::Error { .. }));
    assert!(b.status().await.session.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn preset_apply_is_mirrored_to_everyone() {
    let srv = Srv::new(None).await;
    let (a, b) = (Node::new("alice").await, Node::new("bob").await);
    on_server(&srv, &a, tickets(), &[&b]).await;
    let side = Point::new(100.0, 0.0);
    b.wait_origin(b.id(), side).await;
    a.ok(RequestBody::SavePreset {
        name: "side".into(),
    })
    .await;
    b.wait_status("preset", |s| {
        s.session.as_ref().is_some_and(|s| s.presets == ["side"])
    })
    .await;
    let below = Point::new(0.0, 100.0);
    b.ok(RequestBody::MoveDevice {
        device: b.id(),
        origin: below,
    })
    .await;
    a.wait_origin(b.id(), below).await;
    assert!(matches!(
        b.req(RequestBody::ApplyPreset {
            name: "nope".into()
        })
        .await,
        ResponseBody::Error { .. }
    ));
    b.ok(RequestBody::ApplyPreset {
        name: "side".into(),
    })
    .await;
    a.wait_origin(b.id(), side).await;
    a.ok(RequestBody::DeletePreset {
        name: "side".into(),
    })
    .await;
    b.wait_status("preset deleted", |s| {
        s.session.as_ref().is_some_and(|s| s.presets.is_empty())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn remembered_layout_comes_back_with_the_online_set() {
    let srv = Srv::new(None).await;
    let (a, b, c) = (
        Node::new("alice").await,
        Node::new("bob").await,
        Node::new("carol").await,
    );
    on_server(&srv, &a, tickets(), &[&b]).await;
    // Alice and bob: bob below alice.
    let below = Point::new(0.0, 100.0);
    b.wait_origin(b.id(), Point::new(100.0, 0.0)).await;
    b.ok(RequestBody::MoveDevice {
        device: b.id(),
        origin: below,
    })
    .await;
    a.wait_origin(b.id(), below).await;
    // With carol: bob left of alice.
    let t = a.invite().await;
    assert_eq!(c.join(&t, None).await, ResponseBody::Ok);
    // Bob edits from his own view: an edit based on an older layout is refused.
    b.wait_status("carol placed", |s| {
        s.session
            .as_ref()
            .is_some_and(|s| s.layout.screens(c.id()).is_some())
    })
    .await;
    let left = Point::new(-100.0, 0.0);
    b.ok(RequestBody::MoveDevice {
        device: b.id(),
        origin: left,
    })
    .await;
    a.wait_origin(b.id(), left).await;
    // Carol leaves: the arrangement of alice and bob alone comes back.
    c.ok(RequestBody::LeaveSession).await;
    a.wait_origin(b.id(), below).await;
    // Carol returns: the three-device arrangement comes back.
    let t = a.invite().await;
    assert_eq!(c.join(&t, None).await, ResponseBody::Ok);
    a.wait_origin(b.id(), left).await;
    assert!(a.origin_of(c.id()).await.is_some());
}
