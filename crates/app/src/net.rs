//! The HTTP client the app's own fetches share: a message body's pictures and the updates.

use std::sync::Arc;
use std::time::Duration;

use ureq::Agent;
use ureq::tls::{TlsConfig, TlsProvider};

/// An agent that gives up connecting after 10 seconds and on the whole request after `whole`.
pub(crate) fn agent(whole: Duration) -> Agent {
    Agent::config_builder()
        .user_agent("PMail")
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(whole))
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::Rustls)
                .unversioned_rustls_crypto_provider(Arc::new(ring()))
                .build(),
        )
        .build()
        .into()
}

/// rustls's *ring* provider, deprecated for lacking post-quantum key exchange; aws-lc-rs needs cmake and a C
/// toolchain at build, which the Windows cross-build avoids (as `pmail-ews` does).
#[expect(deprecated, reason = "the only provider that builds without a C toolchain")]
fn ring() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}
