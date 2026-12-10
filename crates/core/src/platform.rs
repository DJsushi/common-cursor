//! Platform traits: the only interface between the daemon and an OS backend.
//!
//! Each platform crate exports `pub fn detect() -> Option<Box<dyn Platform>>` (a cheap runtime
//! check). The daemon tries the detectors in order and logs the winner, so a new platform is a new
//! crate plus one line in the daemon. Backends with thread-affine OS APIs spawn their own thread
//! and talk to it over channels; every trait object here is `Send`.

use async_trait::async_trait;

use crate::{InputEvent, Point, Rect, layout::Barrier};

/// What the local capture backend reports.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CaptureEvent {
    /// Local cursor hit a barrier; `at` is the cursor position (device-local coords), usually
    /// just *outside* the screen. Local input is now grabbed: hidden from the local desktop and
    /// delivered as `Input`. Deliberately no barrier id: `KWin` reports its own internal ids or
    /// none, so the daemon finds the target by applying the crossing rule
    /// ([`Layout::crossing`](crate::layout::Layout::crossing)) to `at`.
    Activated {
        /// Cursor position when the barrier was hit.
        at: Point,
    },
    /// A grabbed local input event.
    Input(InputEvent),
    /// The platform ended the capture on its own (e.g. portal session closed).
    Deactivated,
}

/// Grabs local input when the cursor hits a barrier (sender side).
#[async_trait]
pub trait Capture: Send {
    /// Replace the armed barriers. Empty slice disarms.
    async fn set_barriers(&mut self, barriers: &[Barrier]) -> anyhow::Result<()>;
    /// Wait for the next capture event.
    async fn next(&mut self) -> anyhow::Result<CaptureEvent>;
    /// Stop grabbing. `at`: where to put the local cursor (device-local), if supported.
    async fn release(&mut self, at: Option<Point>) -> anyhow::Result<()>;
}

/// Injects input into the local desktop (receiver side).
#[async_trait]
pub trait Inject: Send {
    /// Must ignore releases whose press it never injected; must release all held on drop.
    async fn inject(&mut self, ev: InputEvent) -> anyhow::Result<()>;
    /// Move the real cursor to an absolute device-local position.
    async fn warp(&mut self, to: Point) -> anyhow::Result<()>;
}

/// One OS backend.
#[async_trait]
pub trait Platform: Send + Sync {
    /// e.g. "wayland-portal". Logged at startup.
    fn name(&self) -> &'static str;
    /// This device's monitors in its own logical coordinates.
    async fn monitors(&self) -> anyhow::Result<Vec<Rect>>;
    /// Start a capture backend.
    async fn capture(&self) -> anyhow::Result<Box<dyn Capture>>;
    /// Start an inject backend.
    async fn inject(&self) -> anyhow::Result<Box<dyn Inject>>;
}
