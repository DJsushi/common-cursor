//! The server's TOML configuration (`--config`).

use std::net::SocketAddr;
use std::path::PathBuf;

use cc_core::DeviceId;
use cc_net::RelayConfig;
use serde::{Deserialize, Deserializer};

/// Server configuration.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Key file and persisted sessions live here.
    pub state_dir: PathBuf,
    /// Relays: `"n0"` (default), `"disabled"` or comma-separated relay URLs, like the daemon.
    #[serde(default, deserialize_with = "relay")]
    pub relay: RelayConfig,
    /// Who may connect.
    #[serde(default)]
    pub mode: Mode,
    /// Devices allowed in [`Mode::Private`] (64-char hex ids, `common-cursor status` shows them).
    #[serde(default)]
    pub allow: Vec<DeviceId>,
    /// Bind only this UDP address (e.g. `"0.0.0.0:7777"` for a fixed firewall port).
    #[serde(default)]
    pub bind: Option<SocketAddr>,
    /// Name sent to members in `Hello`.
    #[serde(default = "default_name")]
    pub name: String,
    /// Embedded `iroh-relay` server (needs the `relay` cargo feature).
    #[serde(default)]
    pub relay_server: Option<RelayServer>,
}

/// Who may connect to the server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Anyone may create sessions; joining follows each session's policy.
    #[default]
    Open,
    /// Only devices on `allow`; others are closed at accept, before `Hello`.
    Private,
}

/// The embedded relay server (`[relay_server]`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayServer {
    /// Public host name (members use `https://<hostname>` as a custom relay).
    pub hostname: String,
    /// Plain HTTP address (captive portal checks, and the relay itself without TLS).
    #[serde(default = "default_http")]
    pub http_bind: SocketAddr,
    /// HTTPS address.
    #[serde(default = "default_https")]
    pub https_bind: SocketAddr,
    /// TLS certificate chain (PEM); needs `key`.
    pub cert: Option<PathBuf>,
    /// TLS private key (PEM).
    pub key: Option<PathBuf>,
    /// Get a certificate from Let's Encrypt for `hostname` with this contact email instead.
    pub acme_contact: Option<String>,
}

impl Config {
    /// Parse a TOML config.
    ///
    /// # Errors
    /// Invalid TOML, unknown fields, bad relay URLs or device ids.
    pub fn from_toml(s: &str) -> anyhow::Result<Self> {
        Ok(toml::from_str(s)?)
    }
}

/// `"n0"`, `"disabled"` or relay URLs.
fn relay<'de, D: Deserializer<'de>>(d: D) -> Result<RelayConfig, D::Error> {
    String::deserialize(d)?
        .parse()
        .map_err(serde::de::Error::custom)
}

/// Default `Hello` name.
fn default_name() -> String {
    "common-cursor-server".into()
}

/// Default relay HTTP address.
fn default_http() -> SocketAddr {
    SocketAddr::from(([0, 0, 0, 0], 80))
}

/// Default relay HTTPS address.
fn default_https() -> SocketAddr {
    SocketAddr::from(([0, 0, 0, 0], 443))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimal_config_takes_defaults() {
        let c = Config::from_toml("state_dir = \"/var/lib/cc\"").unwrap();
        assert_eq!(c.state_dir, PathBuf::from("/var/lib/cc"));
        assert_eq!(c.relay, RelayConfig::N0);
        assert_eq!(c.mode, Mode::Open);
        assert!(c.allow.is_empty() && c.bind.is_none() && c.relay_server.is_none());
    }

    #[test]
    fn full_config_parses() {
        let hex = "ab".repeat(32);
        let c = Config::from_toml(&format!(
            r#"
            state_dir = "/s"
            relay = "https://relay.example.com/"
            mode = "private"
            allow = ["{hex}"]
            bind = "0.0.0.0:7777"
            name = "office server"
            [relay_server]
            hostname = "relay.example.com"
            cert = "/c.pem"
            key = "/k.pem"
            "#
        ))
        .unwrap();
        assert_eq!(
            c.relay,
            RelayConfig::Custom(vec!["https://relay.example.com/".into()])
        );
        assert_eq!(c.mode, Mode::Private);
        assert_eq!(c.allow, vec![DeviceId([0xab; 32])]);
        assert_eq!(c.bind, Some("0.0.0.0:7777".parse().unwrap()));
        let r = c.relay_server.unwrap();
        assert_eq!(r.http_bind, default_http());
        assert_eq!(r.cert, Some(PathBuf::from("/c.pem")));
    }

    #[test]
    fn bad_configs_are_errors() {
        for bad in [
            "",
            "state_dir = \"/s\"\nrelay = \"not a url\"",
            "state_dir = \"/s\"\nmode = \"closed\"",
            "state_dir = \"/s\"\nallow = [\"zz\"]",
            "state_dir = \"/s\"\ntypo = 1",
        ] {
            assert!(Config::from_toml(bad).is_err(), "{bad:?}");
        }
    }
}
