//! Session tests (PLAN.md §13 Agent 1: session).

use super::*;

/// Test device with all bytes `n`.
fn dev(n: u8) -> DeviceId {
    DeviceId([n; 32])
}

/// The host.
const HOST: DeviceId = DeviceId([1; 32]);

/// A full-HD monitor.
fn fhd() -> Vec<Rect> {
    vec![Rect::new(0.0, 0.0, 1920.0, 1080.0)]
}

/// Session with the given policy; the host has joined.
fn session(policy: JoinPolicy, now: Instant) -> SessionState {
    let mut s = SessionState::new(SessionId([7; 16]), "test".into(), policy, HOST);
    assert_eq!(
        s.join(HOST, "host".into(), [1; 3], fhd(), &JoinAuth::None, now),
        JoinOutcome::Accepted
    );
    s
}

/// Join device `n` with `auth`.
fn join(s: &mut SessionState, n: u8, auth: &JoinAuth, now: Instant) -> JoinOutcome {
    s.join(dev(n), format!("dev{n}"), [n; 3], fhd(), auth, now)
}

/// Policy with tickets on, nothing else.
fn tickets() -> JoinPolicy {
    JoinPolicy {
        tickets: true,
        ..JoinPolicy::default()
    }
}

#[test]
fn session_id_displays_as_hex() {
    let mut id = [0u8; 16];
    id[0] = 0xab;
    id[15] = 0x01;
    assert_eq!(
        SessionId(id).to_string(),
        "ab000000000000000000000000000001"
    );
}

#[test]
fn host_is_trusted_and_placed() {
    let s = session(JoinPolicy::default(), Instant::now());
    assert!(s.is_trusted(HOST));
    assert_eq!(s.members().len(), 1);
    assert!(s.members()[0].online);
    assert_eq!(
        s.layout().screens(HOST).unwrap().origin,
        Point::new(0.0, 0.0)
    );
}

#[test]
fn unknown_device_without_credentials_is_rejected() {
    let now = Instant::now();
    let mut s = session(JoinPolicy::default(), now);
    assert_eq!(
        join(&mut s, 2, &JoinAuth::None, now),
        JoinOutcome::Rejected(RejectReason::NotAllowed)
    );
    assert!(!s.is_member(dev(2)));
}

#[test]
fn ticket_accepts_once_and_trusts() {
    let now = Instant::now();
    let mut s = session(tickets(), now);
    s.add_ticket([9; 16], now + DEFAULT_TICKET_TTL);
    assert_eq!(
        join(&mut s, 2, &JoinAuth::Ticket([9; 16]), now),
        JoinOutcome::Accepted
    );
    assert!(s.is_trusted(dev(2)));
    // Placed right of the host.
    assert_eq!(
        s.layout().screens(dev(2)).unwrap().origin,
        Point::new(1920.0, 0.0)
    );
    // Reused by another device: rejected.
    assert_eq!(
        join(&mut s, 3, &JoinAuth::Ticket([9; 16]), now),
        JoinOutcome::Rejected(RejectReason::InvalidCredentials)
    );
    // The trusted device rejoins without credentials.
    s.disconnect(dev(2));
    assert_eq!(join(&mut s, 2, &JoinAuth::None, now), JoinOutcome::Accepted);
}

#[test]
fn expired_or_wrong_ticket_is_rejected() {
    let now = Instant::now();
    let mut s = session(tickets(), now);
    s.add_ticket([9; 16], now + DEFAULT_TICKET_TTL);
    assert_eq!(
        join(&mut s, 2, &JoinAuth::Ticket([8; 16]), now),
        JoinOutcome::Rejected(RejectReason::InvalidCredentials)
    );
    assert_eq!(
        join(
            &mut s,
            2,
            &JoinAuth::Ticket([9; 16]),
            now + DEFAULT_TICKET_TTL
        ),
        JoinOutcome::Rejected(RejectReason::InvalidCredentials)
    );
}

#[test]
fn tickets_disabled_by_policy_are_ignored() {
    let now = Instant::now();
    let mut s = session(JoinPolicy::default(), now);
    s.add_ticket([9; 16], now + DEFAULT_TICKET_TTL);
    assert_eq!(
        join(&mut s, 2, &JoinAuth::Ticket([9; 16]), now),
        JoinOutcome::Rejected(RejectReason::InvalidCredentials)
    );
}

#[test]
fn password_ok_and_bad() {
    let now = Instant::now();
    let policy = JoinPolicy {
        password_hash: Some(hash_password("hunter2", &[3; 16]).unwrap()),
        ..JoinPolicy::default()
    };
    let mut s = session(policy, now);
    assert_eq!(
        join(&mut s, 2, &JoinAuth::Password("wrong".into()), now),
        JoinOutcome::Rejected(RejectReason::InvalidCredentials)
    );
    assert_eq!(
        join(&mut s, 2, &JoinAuth::Password("hunter2".into()), now),
        JoinOutcome::Accepted
    );
    assert!(s.is_trusted(dev(2)));
}

#[test]
fn password_without_configured_hash_is_rejected() {
    let now = Instant::now();
    let mut s = session(JoinPolicy::default(), now);
    assert_eq!(
        join(&mut s, 2, &JoinAuth::Password(String::new()), now),
        JoinOutcome::Rejected(RejectReason::InvalidCredentials)
    );
    assert!(!verify_password("not a phc string", ""));
}

#[test]
fn approval_approve() {
    let now = Instant::now();
    let policy = JoinPolicy {
        approval: true,
        ..JoinPolicy::default()
    };
    let mut s = session(policy, now);
    let JoinOutcome::Pending { request } = join(&mut s, 2, &JoinAuth::None, now) else {
        panic!("expected pending");
    };
    assert!(!s.is_member(dev(2)));
    assert_eq!(s.pending().len(), 1);
    assert_eq!(s.pending()[0].device, dev(2));
    assert_eq!(s.approve(request), Ok(dev(2)));
    assert!(s.is_member(dev(2)) && s.is_trusted(dev(2)));
    assert_eq!(s.pending(), []);
    assert!(s.layout().screens(dev(2)).is_some());
    assert_eq!(
        s.approve(request),
        Err(SessionError::UnknownRequest(request))
    );
}

#[test]
fn approval_deny() {
    let now = Instant::now();
    let policy = JoinPolicy {
        approval: true,
        ..JoinPolicy::default()
    };
    let mut s = session(policy, now);
    // Bad credentials with approval on still go to the host.
    let JoinOutcome::Pending { request } = join(&mut s, 2, &JoinAuth::Password("x".into()), now)
    else {
        panic!("expected pending");
    };
    assert_eq!(s.deny(request), Ok(dev(2)));
    assert!(!s.is_member(dev(2)) && !s.is_trusted(dev(2)));
    assert_eq!(s.pending(), []);
}

#[test]
fn layout_edit_with_stale_version_is_rejected() {
    let now = Instant::now();
    let mut s = session(tickets(), now);
    s.add_ticket([9; 16], now + DEFAULT_TICKET_TTL);
    join(&mut s, 2, &JoinAuth::Ticket([9; 16]), now);
    let v = s.layout().version;
    assert_eq!(
        s.move_device(dev(2), v - 1, Point::new(0.0, 1080.0)),
        Err(SessionError::StaleLayout { current: v })
    );
    assert_eq!(
        s.move_device(dev(2), v, Point::new(100.0, 0.0)),
        Err(SessionError::Layout(LayoutError::Overlap(dev(2), HOST)))
    );
    assert_eq!(s.move_device(dev(2), v, Point::new(0.0, 1080.0)), Ok(()));
    assert_eq!(s.layout().version, v + 1);
}

#[test]
fn offline_member_keeps_slot() {
    let now = Instant::now();
    let mut s = session(tickets(), now);
    s.add_ticket([9; 16], now + DEFAULT_TICKET_TTL);
    join(&mut s, 2, &JoinAuth::Ticket([9; 16]), now);
    let v = s.layout().version;
    s.move_device(dev(2), v, Point::new(0.0, 1080.0)).unwrap();
    s.disconnect(dev(2));
    assert!(s.is_member(dev(2)));
    assert!(!s.members()[1].online);
    assert_eq!(
        s.layout().screens(dev(2)).unwrap().origin,
        Point::new(0.0, 1080.0)
    );
    // Rejoin: online again, same slot.
    join(&mut s, 2, &JoinAuth::None, now);
    assert!(s.members()[1].online);
    assert_eq!(
        s.layout().screens(dev(2)).unwrap().origin,
        Point::new(0.0, 1080.0)
    );
}

#[test]
fn leave_removes_member_and_slot_but_keeps_trust() {
    let now = Instant::now();
    let mut s = session(tickets(), now);
    s.add_ticket([9; 16], now + DEFAULT_TICKET_TTL);
    join(&mut s, 2, &JoinAuth::Ticket([9; 16]), now);
    s.leave(dev(2));
    assert!(!s.is_member(dev(2)));
    assert!(s.layout().screens(dev(2)).is_none());
    assert!(s.is_trusted(dev(2)));
    assert_eq!(
        s.update_monitors(dev(2), fhd()),
        Err(SessionError::NotMember(dev(2)))
    );
}

#[test]
fn persisted_form_drops_pending_and_tickets() {
    let now = Instant::now();
    let policy = JoinPolicy {
        approval: true,
        tickets: true,
        password_hash: None,
    };
    let mut s = session(policy, now);
    s.add_ticket([9; 16], now + DEFAULT_TICKET_TTL);
    join(&mut s, 2, &JoinAuth::None, now);
    let json = serde_json::to_string(&s).unwrap();
    let mut back: SessionState = serde_json::from_str(&json).unwrap();
    back.set_all_offline();
    assert_eq!(back.pending(), []);
    assert!(back.members().iter().all(|m| !m.online));
    assert_eq!(back.layout(), s.layout());
    assert!(back.is_trusted(HOST));
    // Tickets are gone after a restart.
    assert_eq!(
        join(&mut back, 3, &JoinAuth::Ticket([9; 16]), now),
        JoinOutcome::Pending { request: 0 }
    );
}

#[test]
fn join_auth_debug_redacts_secrets() {
    let dbg = format!("{:?}", JoinAuth::Password("hunter2".into()));
    assert!(!dbg.contains("hunter2"));
}

/// Host plus devices 2 and 3 joined by ticket-free trust (side by side: 0, 1920, 3840).
fn three(now: Instant) -> SessionState {
    let mut s = session(JoinPolicy::default(), now);
    for n in [2, 3] {
        s.trusted.insert(dev(n));
        assert_eq!(join(&mut s, n, &JoinAuth::None, now), JoinOutcome::Accepted);
    }
    s
}

/// Canvas origin of `d`.
fn origin(s: &SessionState, d: DeviceId) -> Point {
    s.layout().screens(d).unwrap().origin
}

/// Move `device` to `(x, y)` based on the current version.
fn mv(s: &mut SessionState, device: DeviceId, x: f64, y: f64) {
    let version = s.layout().version;
    s.move_device(device, version, Point::new(x, y)).unwrap();
}

#[test]
fn creator_is_owner_and_others_are_not() {
    let s = three(Instant::now());
    assert!(s.is_owner(HOST));
    assert!(!s.is_owner(dev(2)));
}

#[test]
fn preset_save_apply_delete() {
    let mut s = three(Instant::now());
    s.save_preset("row".into());
    mv(&mut s, dev(3), 0.0, 1080.0);
    let before = s.layout().version;
    s.apply_preset("row").unwrap();
    assert_eq!(origin(&s, dev(3)), Point::new(3840.0, 0.0));
    assert_eq!(
        s.layout().version,
        before + 1,
        "one bump for the whole preset"
    );
    assert_eq!(s.presets(), vec!["row".to_owned()]);
    s.delete_preset("row").unwrap();
    assert_eq!(s.presets(), Vec::<String>::new());
    assert!(matches!(
        s.apply_preset("row"),
        Err(SessionError::UnknownPreset(_))
    ));
    assert!(matches!(
        s.delete_preset("row"),
        Err(SessionError::UnknownPreset(_))
    ));
}

#[test]
fn preset_skips_devices_no_longer_on_the_canvas() {
    let mut s = three(Instant::now());
    s.save_preset("row".into());
    s.leave(dev(3));
    mv(&mut s, dev(2), 0.0, 1080.0);
    s.apply_preset("row").unwrap();
    assert_eq!(origin(&s, dev(2)), Point::new(1920.0, 0.0));
    assert!(s.layout().screens(dev(3)).is_none());
}

#[test]
fn preset_that_would_overlap_is_rejected_unchanged() {
    let mut s = three(Instant::now());
    s.save_preset("row".into());
    s.leave(dev(3));
    // dev 4 takes the spot the preset gives dev 2.
    s.trusted.insert(dev(4));
    join(&mut s, 4, &JoinAuth::None, Instant::now());
    mv(&mut s, dev(2), 0.0, 1080.0);
    mv(&mut s, dev(4), 1920.0, 0.0);
    let before = s.layout().clone();
    assert!(matches!(
        s.apply_preset("row"),
        Err(SessionError::Layout(_))
    ));
    assert_eq!(s.layout(), &before);
}

#[test]
fn layout_is_remembered_per_online_set() {
    let now = Instant::now();
    let mut s = three(now);
    mv(&mut s, dev(3), 0.0, 1080.0); // {1,2,3}: 3 below the host
    s.disconnect(dev(3));
    mv(&mut s, dev(2), 0.0, 2160.0); // {1,2}: 2 far below
    // 3 comes back: the {1,2,3} arrangement returns, including 2's old spot.
    join(&mut s, 3, &JoinAuth::None, now);
    assert_eq!(origin(&s, dev(3)), Point::new(0.0, 1080.0));
    assert_eq!(origin(&s, dev(2)), Point::new(1920.0, 0.0));
    // 3 drops again: the {1,2} arrangement returns.
    s.disconnect(dev(3));
    assert_eq!(origin(&s, dev(2)), Point::new(0.0, 2160.0));
}

#[test]
fn single_device_sets_are_not_remembered() {
    let now = Instant::now();
    let mut s = session(JoinPolicy::default(), now);
    mv(&mut s, HOST, 500.0, 0.0);
    assert_eq!(s.remembered, Vec::new());
}

#[test]
fn owners_presets_and_memory_persist_and_old_files_load() {
    let mut s = three(Instant::now());
    s.save_preset("row".into());
    mv(&mut s, dev(3), 0.0, 1080.0);
    let back: SessionState = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert!(back.is_owner(HOST));
    assert_eq!(back.presets(), vec!["row".to_owned()]);
    assert_eq!(back.remembered.len(), 1);
    // A file from before M3 has none of these fields.
    let mut old: serde_json::Value = serde_json::to_value(&s).unwrap();
    for k in ["owners", "presets", "remembered"] {
        old.as_object_mut().unwrap().remove(k);
    }
    let old: SessionState = serde_json::from_value(old).unwrap();
    assert_eq!(old.presets(), Vec::<String>::new());
}
