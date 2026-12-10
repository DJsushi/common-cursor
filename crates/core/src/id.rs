//! Device identity.
//!
//! A device is identified by its Ed25519 public key, which is also its iroh `EndpointId`. The
//! core crate only stores the raw bytes so it stays free of networking crates; `cc-net`
//! converts to and from iroh types.

use std::fmt;

use serde::de::Error as _;
use serde::ser::Error as _;
use serde::{Deserialize, Serialize};

/// 32-byte Ed25519 public key of a device (= its iroh `EndpointId`).
///
/// `Display` prints a short z-base-32 form for logs and UIs:
///
/// ```
/// let id = cc_core::DeviceId([0; 32]);
/// assert_eq!(id.to_string(), "yyyyyyyy");
/// ```
///
/// Serde writes a 64-char lowercase hex string in human-readable formats (JSON) and the raw
/// bytes in binary ones (postcard). JSON also accepts the older 32-number array.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId(pub [u8; 32]);

impl Serialize for DeviceId {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if s.is_human_readable() {
            let mut hex = String::with_capacity(64);
            for b in self.0 {
                fmt::Write::write_fmt(&mut hex, format_args!("{b:02x}"))
                    .map_err(S::Error::custom)?;
            }
            s.serialize_str(&hex)
        } else {
            self.0.serialize(s)
        }
    }
}

/// JSON forms accepted for a [`DeviceId`].
#[derive(Deserialize)]
#[serde(untagged)]
enum Repr {
    /// 64 hex characters (current form).
    Hex(String),
    /// 32-number array (older form).
    Bytes([u8; 32]),
}

impl<'de> Deserialize<'de> for DeviceId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        if !d.is_human_readable() {
            return <[u8; 32]>::deserialize(d).map(Self);
        }
        match Repr::deserialize(d)? {
            Repr::Bytes(b) => Ok(Self(b)),
            Repr::Hex(h) => parse_hex(&h)
                .map(Self)
                .ok_or_else(|| D::Error::custom("device id must be 64 hex characters")),
        }
    }
}

/// 64 hex characters to 32 bytes.
fn parse_hex(h: &str) -> Option<[u8; 32]> {
    let h = h.as_bytes();
    if h.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (o, pair) in out.iter_mut().zip(h.as_chunks::<2>().0) {
        *o = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

/// z-base-32 alphabet (human-oriented base32, also used by iroh for short ids).
const ZBASE32: &[u8; 32] = b"ybndrfg8ejkmcpqxot1uwisza345h769";

/// Number of key bytes shown by the short form: 5 bytes = 40 bits = exactly 8 characters.
const SHORT_BYTES: usize = 5;

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut bits: u64 = 0;
        for &b in &self.0[..SHORT_BYTES] {
            bits = (bits << 8) | u64::from(b);
        }
        for i in (0..8).rev() {
            let idx = usize::try_from((bits >> (i * 5)) & 0x1f).map_err(|_| fmt::Error)?;
            write!(f, "{}", char::from(ZBASE32[idx]))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::DeviceId;

    /// Short form encodes the first 40 bits, 5 bits per character, most significant first.
    #[test]
    fn display_is_short_zbase32() {
        let mut bytes = [0u8; 32];
        bytes[0] = 0b0000_1000; // first char gets value 1 -> 'b'
        bytes[4] = 0b0001_1111; // last char gets value 31 -> '9'
        bytes[31] = 0xff; // not part of the short form
        assert_eq!(DeviceId(bytes).to_string(), "byyyyyy9");
    }

    /// JSON uses hex, round-trips, accepts the old array form and rejects bad hex.
    #[test]
    fn json_is_hex() {
        let mut bytes = [0u8; 32];
        bytes[0] = 0xab;
        bytes[31] = 0x01;
        let id = DeviceId(bytes);
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"ab{}01\"", "0".repeat(60)));
        assert_eq!(serde_json::from_str::<DeviceId>(&json).unwrap(), id);
        let old = serde_json::to_string(&bytes).unwrap();
        assert_eq!(serde_json::from_str::<DeviceId>(&old).unwrap(), id);
        assert!(serde_json::from_str::<DeviceId>("\"zz\"").is_err());
        assert!(serde_json::from_str::<DeviceId>(&format!("\"{}\"", "g".repeat(64))).is_err());
    }
}
