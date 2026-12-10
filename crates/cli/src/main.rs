//! `common-cursor`: the `daemon` subcommand runs the daemon; every other subcommand is a
//! short-lived IPC client (stub; implemented by M1 Agent 2). See PLAN.md §9.

fn main() -> anyhow::Result<()> {
    cc_daemon::run()
}
