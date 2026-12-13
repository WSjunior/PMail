//! The TLS every connection of the account shares: rustls with *ring* over the web's roots, for IMAP, the token
//! endpoint and the Calendar API alike.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use ureq::Agent;
use ureq::tls::{TlsConfig, TlsProvider};

use crate::Error;

/// rustls's *ring* provider, deprecated for lacking post-quantum key exchange. The other one, aws-lc-rs, needs
/// cmake and a C toolchain at build, which keeps the Windows cross-build simple without.
#[expect(deprecated, reason = "the only provider that builds without a C toolchain")]
fn ring() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// The client side of a TLS connection to a Google server, built once.
pub(crate) fn tls() -> Result<Arc<rustls::ClientConfig>, Error> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(config.clone());
    }
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(ring()))
        .with_safe_default_protocol_versions()
        .map_err(|e| Error::Http(e.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(CONFIG.get_or_init(|| Arc::new(config)).clone())
}

/// An HTTPS client that hands every status back, so Google's error bodies are read rather than lost.
pub(crate) fn agent() -> Agent {
    Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(45)))
        .user_agent("PMail")
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::Rustls)
                .unversioned_rustls_crypto_provider(Arc::new(ring()))
                .build(),
        )
        .build()
        .into()
}

/// Posts a form and answers the status and the body.
pub(crate) fn post_form(agent: &Agent, url: &str, form: &str) -> Result<(u16, String), Error> {
    let mut reply = agent
        .post(url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .send(form)
        .map_err(|e| Error::Http(e.to_string()))?;
    let status = reply.status().as_u16();
    let body = reply
        .body_mut()
        .read_to_string()
        .map_err(|e| Error::Http(e.to_string()))?;
    Ok((status, body))
}
