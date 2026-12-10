//! Serde for fixed-size byte ids (`#[serde(with = "crate::hex")]`): a lowercase hex string in
//! human-readable formats (JSON: IPC, session files, TypeScript `string`), raw bytes in binary
//! ones (postcard wire). JSON also accepts the older number-array form, so session files written
//! before the switch still load.

use std::fmt::Write as _;

use serde::de::Error as _;
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// JSON forms accepted when reading an id.
#[derive(Deserialize)]
#[serde(untagged)]
enum Repr {
    /// Hex string (current form).
    Hex(String),
    /// Number array (older form).
    Bytes(Vec<u8>),
}

/// Write `bytes` as hex (human-readable formats) or as the raw array (binary formats).
pub(crate) fn serialize<S: Serializer, const N: usize>(
    bytes: &[u8; N],
    s: S,
) -> Result<S::Ok, S::Error>
where
    [u8; N]: Serialize,
{
    if !s.is_human_readable() {
        return bytes.serialize(s);
    }
    let mut hex = String::with_capacity(2 * N);
    for b in bytes {
        write!(hex, "{b:02x}").map_err(S::Error::custom)?;
    }
    s.serialize_str(&hex)
}

/// Read what [`serialize`] wrote, or the older number array.
pub(crate) fn deserialize<'de, D: Deserializer<'de>, const N: usize>(
    d: D,
) -> Result<[u8; N], D::Error>
where
    [u8; N]: Deserialize<'de>,
{
    if !d.is_human_readable() {
        return <[u8; N]>::deserialize(d);
    }
    let bytes = match Repr::deserialize(d)? {
        Repr::Hex(h) => decode(&h),
        Repr::Bytes(b) => Some(b),
    };
    bytes
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| D::Error::custom(format!("expected {} hex characters", 2 * N)))
}

/// Hex string to bytes; `None` on odd length or a non-hex character.
fn decode(h: &str) -> Option<Vec<u8>> {
    let (pairs, rest) = h.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs
        .iter()
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
        .collect()
}
