//! Ghost cursor overlay for common-cursor (stub; implemented by M1 Agent 4).
//!
//! Draws every [`Ghost`] as a colored, labeled arrow on a transparent, click-through
//! layer-shell surface per output. See PLAN.md §5.4.

pub use cc_core::Ghost;

/// Blocks the calling (main) thread, drawing the latest ghost list. Returns Ok(()) when `rx`
/// closes; returns Err immediately when no overlay is possible on this desktop.
///
/// # Errors
/// Always, until implemented.
pub fn run(rx: std::sync::mpsc::Receiver<Vec<Ghost>>) -> anyhow::Result<()> {
    drop(rx);
    anyhow::bail!("the overlay is not implemented yet")
}
