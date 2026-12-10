//! IPC messages between the common-cursor daemon and its clients (CLI now, Tauri UI in M2).
//!
//! Transport (PLAN.md §9): Unix socket `$XDG_RUNTIME_DIR/common-cursor.sock`, mode 0600,
//! newline-delimited JSON. A client sends [`Request`]s and gets one [`Response`] per request with
//! the same `id`. After [`RequestBody::Subscribe`] is answered, the connection becomes an event
//! stream: every further line from the daemon is an [`Event`].
//!
//! Every enum is internally tagged (`#[serde(tag = "type")]`) so M2 can generate TypeScript
//! types from it; that is why variants carry named fields instead of bare values.
//!
//! [`client::Client`] is the async client helper used by the CLI (and later the UI).

use std::fmt;

use cc_core::layout::Layout;
use cc_core::session::{JoinRequest, Member, SessionId};
use cc_core::{DeviceId, Point};
use serde::{Deserialize, Serialize};

pub mod client;

#[cfg(test)]
mod tests;

/// A client request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Request {
    /// Chosen by the client, echoed in the [`Response`].
    pub id: u64,
    /// What to do.
    pub body: RequestBody,
}

/// The daemon's answer to one [`Request`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Response {
    /// The request's id.
    pub id: u64,
    /// Outcome.
    pub result: ResponseBody,
}

/// What a client asks the daemon to do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "type")]
pub enum RequestBody {
    /// Current state → [`ResponseBody::Status`].
    Status,
    /// Host a new session with the embedded coordinator.
    Host {
        /// Session display name.
        name: String,
        /// Join policy.
        policy: HostPolicy,
    },
    /// Stop hosting; members are disconnected.
    StopHosting,
    /// Sessions advertised on the LAN → [`ResponseBody::Sessions`].
    Sessions,
    /// Join a session. Progress arrives as events (`StatusChanged`, `MembersChanged`).
    Join {
        /// Which session.
        target: JoinTarget,
        /// Session password, if it has one.
        password: Option<Secret>,
    },
    /// Leave the current session.
    LeaveSession,
    /// Create an invite ticket (host, or owner of a server session) → [`ResponseBody::Ticket`].
    Invite,
    /// Pending join requests (host or owner) → [`ResponseBody::JoinRequests`].
    JoinRequests,
    /// Approve a pending join request.
    ApproveJoin {
        /// Request id.
        id: u64,
    },
    /// Deny a pending join request.
    DenyJoin {
        /// Request id.
        id: u64,
    },
    /// Move a device on the session canvas.
    MoveDevice {
        /// The device to move.
        device: DeviceId,
        /// Its new canvas origin.
        origin: Point,
    },
    /// Set whether `device` may control this PC.
    SetPermission {
        /// The remote device.
        device: DeviceId,
        /// New level.
        level: PermissionLevel,
    },
    /// Answer an [`Event::ControlRequest`].
    AnswerControl {
        /// The control request id.
        request: u64,
        /// The answer.
        answer: ControlAnswer,
    },
    /// Lock (kick every sender, deny all control) or unlock.
    Lock {
        /// `true` = locked.
        locked: bool,
    },
    /// Create a session on a `common-cursor-server` and join it as its owner. Progress arrives
    /// like for `Join`.
    CreateOnServer {
        /// The server's endpoint ticket (`endpoint…`, printed by the server at startup).
        server: String,
        /// Session display name.
        name: String,
        /// Join policy.
        policy: HostPolicy,
    },
    /// Save the current arrangement as a named layout preset.
    SavePreset {
        /// Preset name.
        name: String,
    },
    /// Apply a layout preset.
    ApplyPreset {
        /// Preset name.
        name: String,
    },
    /// Delete a layout preset.
    DeletePreset {
        /// Preset name.
        name: String,
    },
    /// Turn this connection into an [`Event`] stream.
    Subscribe,
}

/// Result of a request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "type")]
pub enum ResponseBody {
    /// Done, nothing to report.
    Ok,
    /// The request failed.
    Error {
        /// Human-readable reason.
        message: String,
    },
    /// Answer to [`RequestBody::Status`].
    Status(Box<Status>),
    /// Answer to [`RequestBody::Sessions`].
    Sessions {
        /// Sessions found on the LAN.
        sessions: Vec<LanSession>,
    },
    /// Answer to [`RequestBody::Invite`].
    Ticket {
        /// The `cc1…` invite ticket.
        ticket: String,
    },
    /// Answer to [`RequestBody::JoinRequests`].
    JoinRequests {
        /// Pending requests.
        requests: Vec<JoinRequest>,
    },
}

/// Something that happened in the daemon, pushed to subscribed clients.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "type")]
pub enum Event {
    /// The daemon's status changed.
    StatusChanged(Status),
    /// Session members changed.
    MembersChanged {
        /// All members.
        members: Vec<Member>,
    },
    /// The session layout changed.
    LayoutChanged {
        /// The new layout.
        layout: Layout,
    },
    /// A device asks to join the hosted session; answer with `ApproveJoin` / `DenyJoin`.
    JoinRequest(JoinRequest),
    /// A device wants to control this PC (permission `ask`); answer with `AnswerControl`
    /// within 15 s or it is denied.
    ControlRequest {
        /// Id to answer with.
        request: u64,
        /// The remote device.
        device: DeviceId,
        /// Its display name.
        name: String,
    },
    /// Who drives the cursor on `receiver` changed.
    FloorChanged {
        /// The device whose floor this is (this device, or a peer we send to).
        receiver: DeviceId,
        /// The new owner, `None` = nobody (or not us, when `receiver` is a peer).
        owner: Option<DeviceId>,
    },
    /// The network path to a peer changed.
    PathChanged(PeerPath),
}

/// Daemon status.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Status {
    /// This device.
    pub device: DeviceId,
    /// This device's display name.
    pub name: String,
    /// Detected platform backend (e.g. "wayland-portal"), `None` if none works.
    pub platform: Option<String>,
    /// Local lock is on.
    pub locked: bool,
    /// The session we are in, if any.
    pub session: Option<SessionInfo>,
    /// Who drives this device's cursor.
    pub floor_owner: Option<DeviceId>,
    /// Network paths to connected peers.
    pub paths: Vec<PeerPath>,
    /// Control permissions set for devices; any device not listed is `ask`.
    pub permissions: Vec<DevicePermission>,
}

/// One device's control permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DevicePermission {
    /// The remote device.
    pub device: DeviceId,
    /// Its level.
    pub level: PermissionLevel,
}

/// The session a daemon is in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SessionInfo {
    /// Session id.
    pub id: SessionId,
    /// Session display name.
    pub name: String,
    /// This daemon hosts it.
    pub hosting: bool,
    /// This device owns it: approves joins and creates invites (always true when hosting).
    pub owner: bool,
    /// Members.
    pub members: Vec<Member>,
    /// Canvas.
    pub layout: Layout,
    /// Layout preset names.
    pub presets: Vec<String>,
}

/// A session advertised on the LAN.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct LanSession {
    /// The hosting device; join with [`JoinTarget::Lan`].
    pub host: DeviceId,
    /// Session id.
    pub session: SessionId,
    /// Session display name.
    pub name: String,
}

/// Current network path to a peer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PeerPath {
    /// The peer.
    pub peer: DeviceId,
    /// `true` = through a relay, `false` = direct.
    pub relay: bool,
    /// Round-trip time in milliseconds, if known.
    pub rtt_ms: Option<f64>,
}

/// Which session to join.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "type")]
pub enum JoinTarget {
    /// A session found on the LAN, by its host.
    Lan {
        /// The hosting device.
        host: DeviceId,
    },
    /// An invite ticket (`cc1…`).
    Ticket {
        /// The ticket string.
        ticket: String,
    },
}

/// Join policy as a client enters it; the daemon hashes the password.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HostPolicy {
    /// Unknown devices wait for approval.
    pub approval: bool,
    /// Invite tickets are accepted.
    pub tickets: bool,
    /// Session password, if any.
    pub password: Option<Secret>,
}

/// Whether a remote device may control this PC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum PermissionLevel {
    /// Always allowed.
    Always,
    /// Ask a client each time (default).
    #[default]
    Ask,
    /// Never allowed.
    Never,
}

/// Answer to a [`Event::ControlRequest`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub enum ControlAnswer {
    /// Allow this time only.
    AllowOnce,
    /// Allow and set the device's permission to `always`.
    Always,
    /// Deny.
    Deny,
}

/// A password. Serializes as a plain string; `Debug` never prints it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(transparent)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}
