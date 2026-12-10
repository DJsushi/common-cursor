//! The embedded `iroh-relay` server (cargo feature `relay`).

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, bail};
use iroh_relay::server::{AcmeConfig, CertConfig, RelayConfig, Server, ServerConfig, TlsConfig};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tracing::{info, warn};

use crate::config::RelayServer;

/// Start the relay: TLS from `cert`/`key`, or Let's Encrypt with `acme_contact` (certificates
/// cached in `<state_dir>/acme`), or plain HTTP when neither is set (testing only).
pub(crate) async fn spawn(cfg: &RelayServer, state_dir: &Path) -> anyhow::Result<Server> {
    // iroh-relay itself uses ring (its `tls-ring` default); the only ring provider is deprecated.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth();
    let cert = match (&cfg.cert, &cfg.key, &cfg.acme_contact) {
        (Some(cert), Some(key), None) => {
            let certs = CertificateDer::pem_file_iter(cert)
                .with_context(|| format!("reading {}", cert.display()))?
                .collect::<Result<Vec<_>, _>>()?;
            let key = PrivateKeyDer::from_pem_file(key)
                .with_context(|| format!("reading {}", key.display()))?;
            Some(CertConfig::Manual {
                server_config: builder.with_single_cert(certs, key)?,
            })
        }
        (None, None, Some(contact)) => Some(CertConfig::LetsEncrypt {
            acme_config: AcmeConfig::letsencrypt(true)
                .domains(vec![cfg.hostname.clone()])
                .contact(vec![format!("mailto:{contact}")])
                .cache_path(state_dir.join("acme")),
            server_config_builder: builder,
        }),
        (None, None, None) => {
            warn!("relay server without TLS: clients only accept it for testing");
            None
        }
        _ => bail!("[relay_server] needs `cert` and `key`, or `acme_contact`, not both"),
    };
    let mut relay = RelayConfig::new(cfg.http_bind);
    relay.tls = cert.map(|c| TlsConfig::new(cfg.https_bind, c));
    let mut config = ServerConfig::default();
    config.relay = Some(relay);
    let server = Server::spawn(config).await?;
    info!(hostname = %cfg.hostname, http = ?server.http_addr(), https = ?server.https_addr(), "relay server running");
    Ok(server)
}
