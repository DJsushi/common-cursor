//! Invite tickets: `cc1…` strings carrying the host's address, the session id and an optional
//! one-time secret (PLAN.md §7). The secret has full entropy, so no PAKE is needed.

use std::fmt;
use std::str::FromStr;

use cc_core::session::SessionId;
use iroh::EndpointAddr;
use iroh_tickets::{ParseError, Ticket};
use serde::{Deserialize, Serialize};

/// An invite to a session.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteTicket {
    /// Where the coordinator is.
    pub addr: EndpointAddr,
    /// Which session.
    pub session: SessionId,
    /// One-time join secret, if the session accepts tickets.
    pub secret: Option<[u8; 16]>,
}

impl fmt::Debug for InviteTicket {
    /// Never prints the secret.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InviteTicket")
            .field("addr", &self.addr)
            .field("session", &self.session)
            .field("secret", &self.secret.map(|_| "<redacted>"))
            .finish()
    }
}

impl Ticket for InviteTicket {
    const KIND: &'static str = "cc1";

    fn encode_bytes(&self) -> Vec<u8> {
        // Serializing plain data into a Vec cannot fail.
        postcard::to_stdvec(self).unwrap_or_default()
    }

    fn decode_bytes(bytes: &[u8]) -> Result<Self, ParseError> {
        Ok(postcard::from_bytes(bytes)?)
    }
}

impl fmt::Display for InviteTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.encode_string())
    }
}

impl FromStr for InviteTicket {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, ParseError> {
        Self::decode_string(s.trim())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    #[test]
    fn round_trips_through_its_string() {
        let id = SecretKey::from_bytes(&[7; 32]).public();
        let t = InviteTicket {
            addr: EndpointAddr::new(id).with_ip_addr("192.168.1.2:4433".parse().unwrap()),
            session: SessionId([3; 16]),
            secret: Some([9; 16]),
        };
        let s = t.to_string();
        assert!(s.starts_with("cc1"), "{s}");
        assert_eq!(s.parse::<InviteTicket>().unwrap(), t);
        assert!(!format!("{t:?}").contains("9, 9"));
        assert!("cc1garbage".parse::<InviteTicket>().is_err());
        assert!(s.replacen("cc1", "xx1", 1).parse::<InviteTicket>().is_err());
    }
}
