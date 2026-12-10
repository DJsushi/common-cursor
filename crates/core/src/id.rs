//! Device identity.
//!
//! A device is identified by its Ed25519 public key, which is also its iroh `EndpointId`. The
//! core crate only stores the raw bytes so it stays free of networking crates; `cc-net`
//! converts to and from iroh types.

use std::fmt;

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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(type = "string"))]
pub struct DeviceId(#[serde(with = "crate::hex")] pub [u8; 32]);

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
