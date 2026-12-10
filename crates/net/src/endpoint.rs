//! The iroh endpoint: device key, relay modes, QUIC liveness settings (PLAN.md §8).

use std::io::Write;
use std::net::SocketAddr;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use anyhow::Context;
use cc_core::DeviceId;
use iroh::endpoint::{QuicTransportConfig, presets};
use iroh::{Endpoint, EndpointId, RelayMode, RelayUrl, SecretKey};
use serde::{Deserialize, Serialize};

/// ALPN of the member ↔ coordinator protocol.
pub const ALPN_COORD: &[u8] = b"common-cursor/coord/1";
/// ALPN of the sender → receiver input protocol.
pub const ALPN_INPUT: &[u8] = b"common-cursor/input/1";

/// QUIC keep-alive interval.
const KEEP_ALIVE: Duration = Duration::from_millis(500);
/// A connection silent this long is dead (held input gets released on both sides).
const IDLE_TIMEOUT: Duration = Duration::from_secs(2);

/// Which relays the endpoint uses.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RelayConfig {
    /// n0's public relays, and address publishing to n0's DNS (pkarr). Rate-limited, no uptime
    /// guarantee: fine as a zero-config default.
    #[default]
    N0,
    /// Your own relays (e.g. `iroh-relay`); nothing goes to n0.
    Custom(Vec<String>),
    /// No relays: direct (LAN) connections only; nothing goes to n0.
    Disabled,
}

impl FromStr for RelayConfig {
    type Err = anyhow::Error;

    /// `n0`, `disabled`, or a comma-separated list of relay URLs.
    fn from_str(s: &str) -> anyhow::Result<Self> {
        Ok(match s {
            "n0" => RelayConfig::N0,
            "disabled" => RelayConfig::Disabled,
            urls => {
                let urls: Vec<String> = urls.split(',').map(|u| u.trim().to_owned()).collect();
                for u in &urls {
                    RelayUrl::from_str(u).with_context(|| format!("invalid relay URL {u:?}"))?;
                }
                RelayConfig::Custom(urls)
            }
        })
    }
}

/// How to bind the endpoint.
#[derive(Clone, Debug)]
pub struct EndpointConfig {
    /// Device secret key bytes.
    pub secret: [u8; 32],
    /// Relay mode.
    pub relay: RelayConfig,
    /// Bind only this socket address (tests use `127.0.0.1:0`); `None` = all interfaces.
    pub bind: Option<SocketAddr>,
}

/// Bind the endpoint, accepting both protocols.
///
/// # Errors
/// Invalid relay URLs or bind failures.
pub async fn bind(cfg: &EndpointConfig) -> anyhow::Result<Endpoint> {
    let transport = QuicTransportConfig::builder()
        .keep_alive_interval(KEEP_ALIVE)
        .max_idle_timeout(Some(IDLE_TIMEOUT.try_into()?))
        .build();
    let mut builder = match &cfg.relay {
        RelayConfig::N0 => Endpoint::builder(presets::N0),
        RelayConfig::Custom(urls) => {
            let urls = urls
                .iter()
                .map(|u| RelayUrl::from_str(u))
                .collect::<Result<Vec<_>, _>>()?;
            Endpoint::builder(presets::Minimal).relay_mode(RelayMode::custom(urls))
        }
        RelayConfig::Disabled => {
            Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled)
        }
    }
    .secret_key(SecretKey::from_bytes(&cfg.secret))
    .alpns(vec![ALPN_COORD.to_vec(), ALPN_INPUT.to_vec()])
    .transport_config(transport);
    if let Some(addr) = cfg.bind {
        builder = builder.clear_ip_transports().bind_addr(addr)?;
    }
    Ok(builder.bind().await?)
}

/// Read the 32-byte device key at `path`, creating it (mode 0600) if missing.
///
/// # Errors
/// I/O errors, or a key file of the wrong size.
pub fn load_or_create_key(path: &Path) -> anyhow::Result<[u8; 32]> {
    match std::fs::read(path) {
        Ok(bytes) => <[u8; 32]>::try_from(bytes.as_slice())
            .map_err(|_| anyhow::anyhow!("{} is not a 32-byte key", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let key: [u8; 32] = rand::random();
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)
                .and_then(|mut f| f.write_all(&key))
                .with_context(|| format!("writing {}", path.display()))?;
            Ok(key)
        }
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// The [`DeviceId`] of an iroh endpoint id.
#[must_use]
pub fn device_id(id: EndpointId) -> DeviceId {
    DeviceId(*id.as_bytes())
}

/// The iroh endpoint id of a device.
///
/// # Errors
/// The bytes are not a valid Ed25519 public key.
pub fn endpoint_id(device: DeviceId) -> anyhow::Result<EndpointId> {
    Ok(EndpointId::from_bytes(&device.0)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_config_parses() {
        assert_eq!("n0".parse::<RelayConfig>().unwrap(), RelayConfig::N0);
        assert_eq!(
            "disabled".parse::<RelayConfig>().unwrap(),
            RelayConfig::Disabled
        );
        assert_eq!(
            "https://a.example/, https://b.example/"
                .parse::<RelayConfig>()
                .unwrap(),
            RelayConfig::Custom(vec![
                "https://a.example/".into(),
                "https://b.example/".into()
            ])
        );
        assert!("not a url".parse::<RelayConfig>().is_err());
    }

    #[test]
    fn key_is_created_once_with_mode_0600() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/device.key");
        let a = load_or_create_key(&path).unwrap();
        let b = load_or_create_key(&path).unwrap();
        assert_eq!(a, b);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
