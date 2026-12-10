//! The common-cursor daemon (stub; implemented by M1 Agent 2).
//!
//! The only crate that knows every other one: it detects the platform, runs capture (sender
//! side) and `cc_core::floor::Floor` (receiver side), talks to peers through `cc-net`, feeds
//! ghosts to `cc-overlay` and serves `cc-ipc` clients. See PLAN.md §3.2–§3.3.

/// Run the daemon until shutdown.
///
/// # Errors
/// Always, until implemented.
pub fn run() -> anyhow::Result<()> {
    anyhow::bail!("the daemon is not implemented yet")
}
