//! The HTTPS client the token endpoint and the Calendar API share: rustls with *ring* over the web's roots.

use std::sync::Arc;
use std::time::Duration;

use ureq::Agent;
use ureq::tls::{TlsConfig, TlsProvider};

use crate::Error;
use crate::auth::Auth;

/// rustls's *ring* provider, deprecated for lacking post-quantum key exchange. The other one, aws-lc-rs, needs
/// cmake and a C toolchain at build, which keeps the Windows cross-build simple without.
#[expect(deprecated, reason = "the only provider that builds without a C toolchain")]
fn ring() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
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

/// Sends the request `send` makes with the agent and the `Authorization` header; the status and the body.
pub(crate) fn authorized(
    auth: &Auth,
    agent: &Agent,
    send: impl FnOnce(&Agent, &str) -> Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<(u16, String), Error> {
    let bearer = format!("Bearer {}", auth.token()?);
    let mut reply = send(agent, &bearer).map_err(|e| Error::Http(e.to_string()))?;
    let status = reply.status().as_u16();
    Ok((status, reply.body_mut().read_to_string().unwrap_or_default()))
}

/// Whether a 403 says the token was granted without the permission the call needs.
pub(crate) fn lacks_scope(body: &str) -> bool {
    body.contains("insufficientPermissions") || body.contains("ACCESS_TOKEN_SCOPE_INSUFFICIENT")
}
