//! Networking for common-cursor (stub; implemented by M1 Agent 2).
//!
//! Will contain: the iroh endpoint with relay modes (`n0` / custom / disabled), `u32` LE +
//! `postcard` framing, the `common-cursor/coord/1` and `common-cursor/input/1` protocols, the
//! coordinator service around `cc_core::session::SessionState` with persistence, invite
//! tickets and mDNS LAN discovery. See PLAN.md §7–§8.
