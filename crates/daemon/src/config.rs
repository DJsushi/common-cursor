//! Daemon configuration and its default paths (XDG base directories).

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use cc_net::RelayConfig;

/// Everything the daemon needs to start.
#[derive(Clone, Debug)]
pub struct Config {
    /// Display name of this device.
    pub name: String,
    /// Cursor color; `None` = derived from the device key.
    pub color: Option<[u8; 3]>,
    /// Relay mode.
    pub relay: RelayConfig,
    /// Bind only this address (tests: `127.0.0.1:0`); `None` = all interfaces.
    pub bind: Option<SocketAddr>,
    /// Advertise and discover sessions on the LAN (mDNS).
    pub mdns: bool,
    /// Owner idle time after which another sender may take over the floor.
    pub handoff_idle: Duration,
    /// Device key file (`$XDG_DATA_HOME/common-cursor/device.key`).
    pub key_path: PathBuf,
    /// State directory (`$XDG_STATE_HOME/common-cursor`): sessions, permissions.
    pub state_dir: PathBuf,
}

impl Default for Config {
    /// Defaults from the environment: host name, n0 relays, mDNS on, 300 ms handoff, XDG paths.
    fn default() -> Self {
        let home = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from);
        let xdg = |var: &str, fallback: &str| {
            std::env::var_os(var)
                .map_or_else(|| home.join(fallback), PathBuf::from)
                .join("common-cursor")
        };
        Self {
            name: host_name(),
            color: None,
            relay: RelayConfig::N0,
            bind: None,
            mdns: true,
            handoff_idle: Duration::from_millis(300),
            key_path: xdg("XDG_DATA_HOME", ".local/share").join("device.key"),
            state_dir: xdg("XDG_STATE_HOME", ".local/state"),
        }
    }
}

/// This machine's host name, or `common-cursor` if unknown.
fn host_name() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
        .map(|s| s.trim().to_owned())
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "common-cursor".to_owned())
}
