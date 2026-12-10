//! Ghost cursor overlay for common-cursor.
//!
//! Draws every [`Ghost`] as a colored, labeled arrow on a transparent, click-through
//! layer-shell surface per output (PLAN.md §5.4). The overlay is the only part of the daemon that
//! must run on the main thread, because Wayland event loops are not `Send`-friendly; the daemon
//! feeds it ghost lists through an [`std::sync::mpsc`] channel.
//!
//! - `render`: pure software rendering (`tiny-skia` + `fontdue`), unit-tested off-screen.
//! - `wayland`: surfaces and buffers (`smithay-client-toolkit`).

mod render;
mod wayland;

pub use cc_core::Ghost;

/// Blocks the calling (main) thread, drawing the latest ghost list. Returns Ok(()) when `rx`
/// closes; returns Err immediately when no overlay is possible on this desktop.
///
/// # Errors
/// No Wayland compositor, no `wlr-layer-shell` (e.g. GNOME), or a lost connection.
pub fn run(rx: std::sync::mpsc::Receiver<Vec<Ghost>>) -> anyhow::Result<()> {
    wayland::run(rx)
}
