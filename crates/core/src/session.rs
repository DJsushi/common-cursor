//! Session state owned by the coordinator: members, joining, trust and the layout.
//!
//! [`SessionState`] is a pure state machine; `cc-net` wraps it with networking, broadcasting and
//! persistence (`$XDG_STATE_HOME/common-cursor/sessions/<id>.json`, the serde form of this
//! type). Join requests are decided in this order (PLAN.md §7):
//!
//! 1. device already trusted → accept,
//! 2. valid, unexpired, unused ticket secret (one-time) → accept + trust,
//! 3. password matches (argon2) → accept + trust,
//! 4. else if the policy wants approval → pending until the host approves or denies,
//! 5. else reject.
//!
//! Randomness (session ids, ticket secrets, password salts) comes from the caller, so this module
//! stays deterministic.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::time::{Duration, Instant};

use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::layout::{Layout, LayoutError};
use crate::{DeviceId, Point, Rect};

#[cfg(test)]
mod tests;

/// How long an invite ticket's secret stays valid by default.
pub const DEFAULT_TICKET_TTL: Duration = Duration::from_mins(10);

/// Random 128-bit session id. `Display` and JSON are lowercase hex (`Display` names its file).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(type = "string"))]
pub struct SessionId(#[serde(with = "crate::hex")] pub [u8; 16]);

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

/// Who may join a session without being trusted already.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinPolicy {
    /// Unknown devices without valid credentials wait for the host's approval.
    pub approval: bool,
    /// Invite ticket secrets are accepted.
    pub tickets: bool,
    /// Argon2 PHC string from [`hash_password`]; `None` = no password login.
    pub password_hash: Option<String>,
}

/// Credentials sent with a join request.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum JoinAuth {
    /// No credentials (trusted devices, or waiting for approval).
    None,
    /// The one-time secret from an invite ticket.
    Ticket([u8; 16]),
    /// The session password in plain text (the transport is encrypted).
    Password(String),
}

impl fmt::Debug for JoinAuth {
    /// Never prints secrets.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            JoinAuth::None => "None",
            JoinAuth::Ticket(_) => "Ticket(<redacted>)",
            JoinAuth::Password(_) => "Password(<redacted>)",
        })
    }
}

/// A device in the session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Member {
    /// The device.
    pub device: DeviceId,
    /// Display name (from its `Hello`).
    pub name: String,
    /// Cursor color (from its `Hello`).
    pub color: [u8; 3],
    /// Currently connected. Offline members keep their layout slot.
    pub online: bool,
}

/// A join request waiting for the host's decision.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct JoinRequest {
    /// Id the host approves or denies by.
    pub id: u64,
    /// The device asking to join.
    pub device: DeviceId,
    /// Its display name.
    pub name: String,
    /// Its cursor color.
    pub color: [u8; 3],
    /// Its monitors, placed on the canvas on approval.
    pub monitors: Vec<Rect>,
}

/// Result of [`SessionState::join`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JoinOutcome {
    /// The device is a member now; broadcast members and layout.
    Accepted,
    /// Waiting for the host; tell the device `Pending`.
    Pending {
        /// The request id.
        request: u64,
    },
    /// Refused.
    Rejected(RejectReason),
}

/// Why a join was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error, Serialize, Deserialize)]
pub enum RejectReason {
    /// Ticket or password was wrong, expired or already used.
    #[error("invalid, expired or already used credentials")]
    InvalidCredentials,
    /// No credentials and the session does not take join requests.
    #[error("this session does not accept unknown devices")]
    NotAllowed,
    /// The host denied the request.
    #[error("the host denied the request")]
    Denied,
}

/// Errors of session operations.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum SessionError {
    /// No pending request with this id.
    #[error("no pending join request {0}")]
    UnknownRequest(u64),
    /// The device is not a member.
    #[error("device {0} is not a member")]
    NotMember(DeviceId),
    /// A layout edit was based on an old version; send the client the current layout.
    #[error("layout edit based on a stale version (current is {current})")]
    StaleLayout {
        /// The current layout version.
        current: u64,
    },
    /// The layout edit itself is invalid.
    #[error(transparent)]
    Layout(#[from] LayoutError),
    /// Password hashing failed.
    #[error("password hashing failed: {0}")]
    Password(String),
    /// No preset with this name.
    #[error("no preset named {0:?}")]
    UnknownPreset(String),
}

/// A one-time invite secret.
#[derive(Clone, Debug)]
struct Ticket {
    /// The 128-bit secret.
    secret: [u8; 16],
    /// Invalid from this instant on.
    expires: Instant,
}

/// The coordinator's state of one session.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionState {
    /// Session id.
    pub id: SessionId,
    /// Display name.
    pub name: String,
    /// Join policy.
    pub policy: JoinPolicy,
    /// Members in join order.
    members: Vec<Member>,
    /// Devices that may rejoin without credentials.
    trusted: BTreeSet<DeviceId>,
    /// The canvas, source of truth for every member.
    layout: Layout,
    /// Waiting join requests (not persisted).
    #[serde(skip)]
    pending: Vec<JoinRequest>,
    /// Next join request id (not persisted).
    #[serde(skip)]
    next_request: u64,
    /// Unused invite secrets (not persisted: they expire within minutes).
    #[serde(skip)]
    tickets: Vec<Ticket>,
    /// Devices that approve joins and create invites: the session's creator.
    #[serde(default)]
    owners: BTreeSet<DeviceId>,
    /// Named layouts: canvas origin per device.
    #[serde(default)]
    presets: BTreeMap<String, Vec<(DeviceId, Point)>>,
    /// Last arrangement per set of online devices, oldest first (at most [`MAX_REMEMBERED`]).
    #[serde(default)]
    remembered: Vec<Remembered>,
}

/// How many online-device sets [`SessionState`] remembers an arrangement for.
const MAX_REMEMBERED: usize = 32;

/// The arrangement last used while exactly `devices` were online.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Remembered {
    /// The online devices (at least two).
    devices: BTreeSet<DeviceId>,
    /// Their canvas origins.
    origins: Vec<(DeviceId, Point)>,
}

impl SessionState {
    /// A new session. `host` is trusted and its owner, so its own daemon joins with [`JoinAuth::None`].
    #[must_use]
    pub fn new(id: SessionId, name: String, policy: JoinPolicy, host: DeviceId) -> Self {
        Self {
            id,
            name,
            policy,
            members: Vec::new(),
            trusted: BTreeSet::from([host]),
            layout: Layout::default(),
            pending: Vec::new(),
            next_request: 0,
            tickets: Vec::new(),
            owners: BTreeSet::from([host]),
            presets: BTreeMap::new(),
            remembered: Vec::new(),
        }
    }

    /// Mark every member offline. Call after loading persisted state.
    pub fn set_all_offline(&mut self) {
        for m in &mut self.members {
            m.online = false;
        }
    }

    /// Register a one-time invite secret valid until `expires`
    /// (usually `now + DEFAULT_TICKET_TTL`).
    pub fn add_ticket(&mut self, secret: [u8; 16], expires: Instant) {
        self.tickets.push(Ticket { secret, expires });
    }

    /// Handle a join request from `device`, whose key the transport has authenticated.
    pub fn join(
        &mut self,
        device: DeviceId,
        name: String,
        color: [u8; 3],
        monitors: Vec<Rect>,
        auth: &JoinAuth,
        now: Instant,
    ) -> JoinOutcome {
        self.tickets.retain(|t| t.expires > now);
        let ok = self.trusted.contains(&device)
            || match auth {
                JoinAuth::None => false,
                JoinAuth::Ticket(secret) => {
                    let found = self
                        .tickets
                        .iter()
                        .position(|t| self.policy.tickets && ct_eq(&t.secret, secret));
                    found.map(|i| self.tickets.remove(i)).is_some()
                }
                JoinAuth::Password(pw) => self
                    .policy
                    .password_hash
                    .as_deref()
                    .is_some_and(|hash| verify_password(hash, pw)),
            };
        if ok {
            self.accept(device, name, color, monitors);
            return JoinOutcome::Accepted;
        }
        if !self.policy.approval {
            return JoinOutcome::Rejected(match auth {
                JoinAuth::None => RejectReason::NotAllowed,
                _ => RejectReason::InvalidCredentials,
            });
        }
        self.pending.retain(|r| r.device != device);
        let request = self.next_request;
        self.next_request += 1;
        self.pending.push(JoinRequest {
            id: request,
            device,
            name,
            color,
            monitors,
        });
        JoinOutcome::Pending { request }
    }

    /// The host approves a pending request: the device becomes a trusted member.
    ///
    /// # Errors
    /// [`SessionError::UnknownRequest`].
    pub fn approve(&mut self, request: u64) -> Result<DeviceId, SessionError> {
        let r = self.take_pending(request)?;
        let device = r.device;
        self.accept(r.device, r.name, r.color, r.monitors);
        Ok(device)
    }

    /// The host denies a pending request. Returns the device to send `Rejected` to.
    ///
    /// # Errors
    /// [`SessionError::UnknownRequest`].
    pub fn deny(&mut self, request: u64) -> Result<DeviceId, SessionError> {
        self.take_pending(request).map(|r| r.device)
    }

    /// A member reports new monitors (first report or hotplug).
    ///
    /// # Errors
    /// [`SessionError::NotMember`].
    pub fn update_monitors(
        &mut self,
        device: DeviceId,
        monitors: Vec<Rect>,
    ) -> Result<(), SessionError> {
        if !self.is_member(device) {
            return Err(SessionError::NotMember(device));
        }
        self.layout.update_monitors(device, monitors);
        Ok(())
    }

    /// Move `device` on the canvas. The edit names the layout version it was based on; a stale
    /// version is rejected (last write wins among fresh edits).
    ///
    /// # Errors
    /// [`SessionError::StaleLayout`] or [`SessionError::Layout`]; the layout is unchanged then.
    pub fn move_device(
        &mut self,
        device: DeviceId,
        base_version: u64,
        origin: Point,
    ) -> Result<(), SessionError> {
        if base_version != self.layout.version {
            return Err(SessionError::StaleLayout {
                current: self.layout.version,
            });
        }
        self.layout.move_device(device, origin)?;
        self.remember();
        Ok(())
    }

    /// A member's connection dropped: it stays a member, offline, and keeps its layout slot.
    /// A pending request from it is dropped. May restore the arrangement remembered for the
    /// remaining online devices: compare [`Layout::version`] before and after to know whether to
    /// broadcast the layout.
    pub fn disconnect(&mut self, device: DeviceId) {
        if let Some(m) = self.members.iter_mut().find(|m| m.device == device) {
            m.online = false;
        }
        self.pending.retain(|r| r.device != device);
        self.restore();
    }

    /// A member left on purpose: removed with its layout slot, but still trusted. May restore a
    /// remembered arrangement, like [`Self::disconnect`].
    pub fn leave(&mut self, device: DeviceId) {
        self.members.retain(|m| m.device != device);
        self.pending.retain(|r| r.device != device);
        self.layout.remove(device);
        self.restore();
    }

    /// All members, online and offline, in join order.
    #[must_use]
    pub fn members(&self) -> &[Member] {
        &self.members
    }

    /// Whether `device` is a member (online or offline).
    #[must_use]
    pub fn is_member(&self, device: DeviceId) -> bool {
        self.members.iter().any(|m| m.device == device)
    }

    /// Whether `device` may rejoin without credentials.
    #[must_use]
    pub fn is_trusted(&self, device: DeviceId) -> bool {
        self.trusted.contains(&device)
    }

    /// Join requests waiting for the host.
    #[must_use]
    pub fn pending(&self) -> &[JoinRequest] {
        &self.pending
    }

    /// The canvas.
    #[must_use]
    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// Whether `device` owns the session (approves joins, creates invites).
    #[must_use]
    pub fn is_owner(&self, device: DeviceId) -> bool {
        self.owners.contains(&device)
    }

    /// Preset names, sorted.
    #[must_use]
    pub fn presets(&self) -> Vec<String> {
        self.presets.keys().cloned().collect()
    }

    /// Save the current arrangement as preset `name` (replacing one with that name).
    pub fn save_preset(&mut self, name: String) {
        let origins = self.origins(|_| true);
        self.presets.insert(name, origins);
    }

    /// Move every device the preset knows and that is still on the canvas to its saved origin, in
    /// one layout version.
    ///
    /// # Errors
    /// [`SessionError::UnknownPreset`], or [`SessionError::Layout`] if the result would overlap
    /// (a device that joined since can sit in the way); the layout is unchanged then.
    pub fn apply_preset(&mut self, name: &str) -> Result<(), SessionError> {
        let origins = self
            .presets
            .get(name)
            .ok_or_else(|| SessionError::UnknownPreset(name.to_owned()))?
            .clone();
        self.set_origins(&origins)?;
        self.remember();
        Ok(())
    }

    /// Delete preset `name`.
    ///
    /// # Errors
    /// [`SessionError::UnknownPreset`].
    pub fn delete_preset(&mut self, name: &str) -> Result<(), SessionError> {
        self.presets
            .remove(name)
            .map(|_| ())
            .ok_or_else(|| SessionError::UnknownPreset(name.to_owned()))
    }

    /// Canvas origins of the devices on the canvas that pass `keep`.
    fn origins(&self, keep: impl Fn(DeviceId) -> bool) -> Vec<(DeviceId, Point)> {
        self.layout
            .devices
            .iter()
            .filter(|d| keep(d.device))
            .map(|d| (d.device, d.origin))
            .collect()
    }

    /// Put the listed devices that are on the canvas at their origins in one version bump. Changes
    /// nothing if the result is invalid or identical.
    fn set_origins(&mut self, origins: &[(DeviceId, Point)]) -> Result<(), LayoutError> {
        let mut next = self.layout.clone();
        for (device, origin) in origins {
            if let Some(d) = next.devices.iter_mut().find(|d| d.device == *device) {
                d.origin = *origin;
            }
        }
        if next.devices == self.layout.devices {
            return Ok(());
        }
        next.validate()?;
        next.version += 1;
        self.layout = next;
        Ok(())
    }

    /// The devices online right now.
    fn online(&self) -> BTreeSet<DeviceId> {
        self.members
            .iter()
            .filter(|m| m.online)
            .map(|m| m.device)
            .collect()
    }

    /// Remember the current arrangement for the current online set (two or more devices).
    fn remember(&mut self) {
        let devices = self.online();
        if devices.len() < 2 {
            return;
        }
        let origins = self.origins(|d| devices.contains(&d));
        self.remembered.retain(|r| r.devices != devices);
        self.remembered.push(Remembered { devices, origins });
        if self.remembered.len() > MAX_REMEMBERED {
            self.remembered.remove(0);
        }
    }

    /// Restore the arrangement remembered for the current online set, if any.
    fn restore(&mut self) {
        let devices = self.online();
        if let Some(r) = self.remembered.iter().find(|r| r.devices == devices) {
            let origins = r.origins.clone();
            // A memory that no longer fits (a device in the way) is skipped; the next edit
            // replaces it.
            let _ = self.set_origins(&origins);
        }
    }

    /// Make `device` a trusted, online member with a layout slot.
    fn accept(&mut self, device: DeviceId, name: String, color: [u8; 3], monitors: Vec<Rect>) {
        self.trusted.insert(device);
        self.pending.retain(|r| r.device != device);
        if let Some(m) = self.members.iter_mut().find(|m| m.device == device) {
            m.name = name;
            m.color = color;
            m.online = true;
        } else {
            self.members.push(Member {
                device,
                name,
                color,
                online: true,
            });
        }
        if self.layout.screens(device).is_none() {
            self.layout.place_new(device, monitors);
        } else if !monitors.is_empty() {
            self.layout.update_monitors(device, monitors);
        }
        self.restore();
    }

    /// Remove and return a pending request.
    fn take_pending(&mut self, request: u64) -> Result<JoinRequest, SessionError> {
        let i = self
            .pending
            .iter()
            .position(|r| r.id == request)
            .ok_or(SessionError::UnknownRequest(request))?;
        Ok(self.pending.remove(i))
    }
}

/// Argon2id PHC string for `password` with the caller's random `salt`.
///
/// # Errors
/// [`SessionError::Password`] if argon2 fails (it does not for 16-byte salts).
pub fn hash_password(password: &str, salt: &[u8; 16]) -> Result<String, SessionError> {
    Argon2::default()
        .hash_password_with_salt(password.as_bytes(), salt)
        .map(|h| h.to_string())
        .map_err(|e| SessionError::Password(e.to_string()))
}

/// Whether `password` matches a PHC `hash` from [`hash_password`]. Constant time in the
/// password; `false` for malformed hashes.
#[must_use]
pub fn verify_password(hash: &str, password: &str) -> bool {
    Argon2::default()
        .verify_password(password.as_bytes(), hash)
        .is_ok()
}

/// Constant-time equality of two secrets.
fn ct_eq(a: &[u8; 16], b: &[u8; 16]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}
