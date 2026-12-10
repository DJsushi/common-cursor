//! Pure core logic of common-cursor.
//!
//! Everything here is deterministic and free of I/O, async runtimes and OS crates, so it can be
//! unit-tested exhaustively and shared by every other crate:
//!
//! - [`DeviceId`], geometry ([`Point`], [`Rect`], [`Edge`]) and [`InputEvent`]s,
//! - [`layout`]: the shared canvas, barriers and the crossing rule,
//! - [`floor`]: who drives the real cursor on a receiver, and ghost cursors,
//! - [`session`]: the coordinator's join/trust/layout state machine,
//! - [`platform`]: the traits OS backends implement.
//!
//! Time is always passed in as `now: Instant`; nothing here reads a clock.

mod event;
mod geometry;
mod ghost;
mod hex;
mod id;

pub mod floor;
pub mod layout;
pub mod platform;
pub mod session;

pub use event::{Axis, Button, InputEvent};
pub use geometry::{Edge, Point, Rect};
pub use ghost::Ghost;
pub use id::DeviceId;
