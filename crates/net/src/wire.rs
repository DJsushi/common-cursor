//! Wire messages of both protocols (PLAN.md §8). Encoded with `postcard` inside
//! [`framing`](crate::framing) frames; the first message both ways on every stream is [`Hello`].

use std::fmt;

use cc_core::layout::Layout;
use cc_core::session::{JoinAuth, JoinRequest, Member, RejectReason, SessionId};
use cc_core::{DeviceId, InputEvent, Point, Rect};
use iroh::EndpointAddr;
use serde::{Deserialize, Serialize};

/// Protocol version sent in [`Hello`]; a mismatch closes the stream. Bump it on every message
/// change: postcard enums are not forward compatible.
pub const PROTO_VERSION: u16 = 2;

/// First message on every stream, both ways.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// [`PROTO_VERSION`] of the sender.
    pub proto: u16,
    /// Display name of the device.
    pub name: String,
    /// Cursor color of the device.
    pub color: [u8; 3],
}

/// Member → coordinator (`common-cursor/coord/1`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ToCoord {
    /// Ask to join `session`. `addr` is how other members reach this device; the coordinator
    /// hands it to them in [`FromCoord::Peers`]. Send [`ToCoord::Monitors`] first: the join
    /// places the device with the last reported monitors.
    Join {
        /// The session.
        session: SessionId,
        /// Credentials.
        auth: JoinAuth,
        /// This device's current address.
        addr: EndpointAddr,
    },
    /// This device's monitors (before joining, and on every change).
    Monitors(Vec<Rect>),
    /// Move any device on the canvas, based on layout version `base_version`.
    MoveDevice {
        /// Layout version the edit is based on; stale edits are answered with the current layout.
        base_version: u64,
        /// The device to move.
        device: DeviceId,
        /// Its new canvas origin.
        origin: Point,
    },
    /// Leave the session on purpose (the layout slot is removed).
    Leave,
    /// Create a session and join it as its owner (server only; an embedded coordinator answers
    /// `Rejected { NotAllowed }`). Answered like [`ToCoord::Join`].
    Create {
        /// Session display name.
        name: String,
        /// Who may join.
        policy: NewPolicy,
        /// This device's current address.
        addr: EndpointAddr,
    },
    /// Approve or deny a pending join request (owner only).
    Decide {
        /// The request id.
        request: u64,
        /// `true` = approve.
        approve: bool,
    },
    /// Create an invite ticket (owner only); answered with [`FromCoord::Invite`].
    Invite,
    /// Save the current arrangement as a named preset.
    SavePreset {
        /// Preset name.
        name: String,
    },
    /// Apply a preset.
    ApplyPreset {
        /// Preset name.
        name: String,
    },
    /// Delete a preset.
    DeletePreset {
        /// Preset name.
        name: String,
    },
}

/// Join policy of a session created on a server; the server hashes the password.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewPolicy {
    /// Unknown devices wait for an owner's approval.
    pub approval: bool,
    /// Invite tickets are accepted.
    pub tickets: bool,
    /// Session password in plain text (the transport is encrypted).
    pub password: Option<String>,
}

impl fmt::Debug for NewPolicy {
    /// Never prints the password.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewPolicy")
            .field("approval", &self.approval)
            .field("tickets", &self.tickets)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// Coordinator → member (`common-cursor/coord/1`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FromCoord {
    /// The device is a member now.
    Welcome {
        /// Session id (new to a device that created the session).
        session: SessionId,
        /// Session display name.
        session_name: String,
        /// All members.
        members: Vec<Member>,
        /// The canvas.
        layout: Layout,
        /// The device owns the session (approves joins, creates invites).
        owner: bool,
        /// Preset names.
        presets: Vec<String>,
    },
    /// Waiting for the host's approval.
    Pending,
    /// Join refused; the stream ends.
    Rejected {
        /// Why.
        reason: RejectReason,
    },
    /// Members changed.
    Members(Vec<Member>),
    /// Layout changed (or an edit was rejected: this is the current one).
    Layout(Layout),
    /// Addresses of the online members, so members can dial each other without DNS.
    Peers(Vec<EndpointAddr>),
    /// A device asks to join (sent to online owners).
    JoinRequest(JoinRequest),
    /// Answer to [`ToCoord::Invite`].
    Invite {
        /// A `cc1…` invite ticket.
        ticket: String,
    },
    /// Preset names changed.
    Presets(Vec<String>),
    /// A request was refused (not the owner, unknown or overlapping preset, …).
    Error {
        /// Human-readable reason.
        message: String,
    },
    /// The session ended on purpose: leave and do not rejoin.
    Closed,
}

/// Sender → receiver (`common-cursor/input/1`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ToReceiver {
    /// The sender's cursor arrives at `at` (receiver-local coordinates).
    Enter {
        /// Arrival point.
        at: Point,
    },
    /// One input event.
    Input(InputEvent),
}

/// Receiver → sender (`common-cursor/input/1`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ToSender {
    /// The sender's cursor left the receiver at this canvas point.
    Leave {
        /// Canvas point where the cursor continues.
        canvas: Point,
    },
    /// Whether the sender now owns the receiver's floor.
    Floor {
        /// `true` = owner.
        owner: bool,
    },
    /// Control is not allowed (permission, lock); release the capture.
    Denied,
}
