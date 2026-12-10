//! Networking for common-cursor (PLAN.md §7–§8).
//!
//! - [`endpoint`]: the iroh endpoint (device key, relay modes `n0` / custom / disabled, QUIC
//!   keep-alive 500 ms and idle timeout 2 s so a dead peer is noticed fast).
//! - [`framing`]: `u32` LE length + `postcard` payload on every stream.
//! - [`wire`]: messages of `common-cursor/coord/1` and `common-cursor/input/1`.
//! - [`link`]: one framed bi stream per connection, bridged into channels.
//! - [`coordinator`]: the session service around `cc_core::session::SessionState`, with
//!   persistence.
//! - [`ticket`]: `cc1…` invite tickets.
//! - [`discovery`]: mDNS LAN discovery.
//!
//! Path selection (relay vs. direct) is iroh's job; [`link::watch_paths`] reports it.

pub mod coordinator;
pub mod discovery;
pub mod endpoint;
pub mod framing;
pub mod link;
pub mod ticket;
pub mod wire;

pub use endpoint::{ALPN_COORD, ALPN_INPUT, RelayConfig, device_id, endpoint_id};
pub use iroh::{Endpoint, EndpointAddr};
