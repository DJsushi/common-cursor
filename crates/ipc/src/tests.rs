//! IPC serde tests: every message round-trips, and the JSON tag shape is pinned.

use super::*;
use cc_core::layout::DeviceScreens;
use cc_core::{Rect, session::JoinRequest};
use serde::de::DeserializeOwned;

/// Test device with all bytes `n`.
fn dev(n: u8) -> DeviceId {
    DeviceId([n; 32])
}

/// JSON round trip.
fn round_trip<T: Serialize + DeserializeOwned + PartialEq + fmt::Debug>(value: &T) {
    let json = serde_json::to_string(value).unwrap();
    assert!(!json.contains('\n'), "must fit one line: {json}");
    let back: T = serde_json::from_str(&json).unwrap();
    assert_eq!(&back, value, "{json}");
}

/// A status with every field filled.
fn status() -> Status {
    Status {
        device: dev(1),
        name: "alice".into(),
        platform: Some("wayland-portal".into()),
        locked: false,
        session: Some(SessionInfo {
            id: SessionId([2; 16]),
            name: "office".into(),
            hosting: true,
            owner: true,
            members: vec![member()],
            layout: layout(),
            presets: vec!["desk".into()],
        }),
        floor_owner: Some(dev(3)),
        paths: vec![path()],
        permissions: vec![DevicePermission {
            device: dev(2),
            level: PermissionLevel::Always,
        }],
    }
}

/// A member.
fn member() -> Member {
    Member {
        device: dev(1),
        name: "alice".into(),
        color: [255, 0, 0],
        online: true,
    }
}

/// A one-device layout.
fn layout() -> Layout {
    Layout {
        version: 3,
        devices: vec![DeviceScreens {
            device: dev(1),
            origin: Point::new(0.0, 0.0),
            monitors: vec![Rect::new(0.0, 0.0, 1920.0, 1080.0)],
        }],
    }
}

/// A join request.
fn join_request() -> JoinRequest {
    JoinRequest {
        id: 4,
        device: dev(2),
        name: "bob".into(),
        color: [0, 0, 255],
        monitors: vec![Rect::new(0.0, 0.0, 800.0, 600.0)],
    }
}

/// A peer path.
fn path() -> PeerPath {
    PeerPath {
        peer: dev(2),
        relay: false,
        rtt_ms: Some(1.5),
    }
}

#[test]
fn every_request_round_trips() {
    let bodies = vec![
        RequestBody::Status,
        RequestBody::Host {
            name: "office".into(),
            policy: HostPolicy {
                approval: true,
                tickets: true,
                password: Some(Secret("pw".into())),
            },
        },
        RequestBody::StopHosting,
        RequestBody::Sessions,
        RequestBody::Join {
            target: JoinTarget::Lan { host: dev(1) },
            password: None,
        },
        RequestBody::Join {
            target: JoinTarget::Ticket {
                ticket: "cc1abc".into(),
            },
            password: Some(Secret("pw".into())),
        },
        RequestBody::LeaveSession,
        RequestBody::Invite,
        RequestBody::JoinRequests,
        RequestBody::ApproveJoin { id: 4 },
        RequestBody::DenyJoin { id: 4 },
        RequestBody::MoveDevice {
            device: dev(2),
            origin: Point::new(1920.0, -10.5),
        },
        RequestBody::SetPermission {
            device: dev(2),
            level: PermissionLevel::Always,
        },
        RequestBody::AnswerControl {
            request: 9,
            answer: ControlAnswer::AllowOnce,
        },
        RequestBody::Lock { locked: true },
        RequestBody::CreateOnServer {
            server: "endpointabc".into(),
            name: "office".into(),
            policy: HostPolicy::default(),
        },
        RequestBody::SavePreset {
            name: "desk".into(),
        },
        RequestBody::ApplyPreset {
            name: "desk".into(),
        },
        RequestBody::DeletePreset {
            name: "desk".into(),
        },
        RequestBody::Subscribe,
    ];
    for (id, body) in bodies.into_iter().enumerate() {
        round_trip(&Request {
            id: id as u64,
            body,
        });
    }
}

#[test]
fn every_response_round_trips() {
    for result in [
        ResponseBody::Ok,
        ResponseBody::Error {
            message: "nope".into(),
        },
        ResponseBody::Status(Box::new(status())),
        ResponseBody::Sessions {
            sessions: vec![LanSession {
                host: dev(1),
                session: SessionId([2; 16]),
                name: "office".into(),
            }],
        },
        ResponseBody::Ticket {
            ticket: "cc1abc".into(),
        },
        ResponseBody::JoinRequests {
            requests: vec![join_request()],
        },
    ] {
        round_trip(&Response { id: 7, result });
    }
}

#[test]
fn every_event_round_trips() {
    for event in [
        Event::StatusChanged(status()),
        Event::MembersChanged {
            members: vec![member()],
        },
        Event::LayoutChanged { layout: layout() },
        Event::JoinRequest(join_request()),
        Event::ControlRequest {
            request: 1,
            device: dev(2),
            name: "bob".into(),
        },
        Event::FloorChanged {
            receiver: dev(1),
            owner: None,
        },
        Event::PathChanged(path()),
    ] {
        round_trip(&event);
    }
}

#[test]
fn json_tag_shape() {
    assert_eq!(
        json(&Request {
            id: 1,
            body: RequestBody::Status
        }),
        r#"{"id":1,"body":{"type":"Status"}}"#
    );
    assert_eq!(
        json(&Request {
            id: 2,
            body: RequestBody::ApproveJoin { id: 5 }
        }),
        r#"{"id":2,"body":{"type":"ApproveJoin","id":5}}"#
    );
    assert_eq!(
        json(&RequestBody::Join {
            target: JoinTarget::Ticket {
                ticket: "cc1x".into()
            },
            password: Some(Secret("pw".into())),
        }),
        r#"{"type":"Join","target":{"type":"Ticket","ticket":"cc1x"},"password":"pw"}"#
    );
    assert_eq!(
        json(&RequestBody::AnswerControl {
            request: 3,
            answer: ControlAnswer::AllowOnce
        }),
        r#"{"type":"AnswerControl","request":3,"answer":"allow-once"}"#
    );
    assert_eq!(
        json(&RequestBody::SetPermission {
            device: DeviceId([0; 32]),
            level: PermissionLevel::Never
        }),
        format!(
            r#"{{"type":"SetPermission","device":"{}","level":"never"}}"#,
            "0".repeat(64)
        )
    );
    assert_eq!(
        json(&Response {
            id: 4,
            result: ResponseBody::Error {
                message: "no session".into()
            }
        }),
        r#"{"id":4,"result":{"type":"Error","message":"no session"}}"#
    );
    assert_eq!(
        json(&Event::PathChanged(PeerPath {
            peer: DeviceId([0; 32]),
            relay: true,
            rtt_ms: None
        })),
        format!(
            r#"{{"type":"PathChanged","peer":"{}","relay":true,"rtt_ms":null}}"#,
            "0".repeat(64)
        )
    );
}

#[test]
fn secrets_are_not_debug_printed() {
    let req = RequestBody::Join {
        target: JoinTarget::Lan { host: dev(1) },
        password: Some(Secret("hunter2".into())),
    };
    assert!(!format!("{req:?}").contains("hunter2"));
}

/// Compact JSON string.
fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap()
}

/// Writes the TypeScript bindings the UI imports to `ui/src/ipc/` (only with `--features ts`;
/// `scripts/check.sh` enables it, so the bindings never go stale). `u64` ids map to `number`:
/// they are counters far below 2^53.
#[cfg(feature = "ts")]
#[test]
fn export_typescript_bindings() {
    use ts_rs::{Config, TS};
    let cfg = Config::new()
        .with_large_int("number")
        .with_out_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../ui/src/ipc"));
    Request::export_all(&cfg).unwrap();
    Response::export_all(&cfg).unwrap();
    Event::export_all(&cfg).unwrap();
}
