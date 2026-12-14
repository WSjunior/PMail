//! One HTTP exchange, and the ureq transport that performs it. Redirects and status codes are the client's.

use std::sync::Arc;
use std::time::Duration;

use ureq::Agent;
use ureq::tls::{TlsConfig, TlsProvider};

use crate::Error;

/// What an address book may answer, at most: a multiget of 500 cards with photos stays below it.
const LIMIT: u64 = 64 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Request {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: String,
}

impl Request {
    #[cfg(test)]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Response {
    pub status: u16,
    /// Names in lower case.
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

pub(crate) trait Transport: Send + Sync {
    fn send(&self, request: &Request) -> Result<Response, Error>;
}

/// ureq with rustls on *ring*, following no redirect itself: the client follows them keeping the method and body.
pub(crate) struct Ureq {
    agent: Agent,
}

impl Ureq {
    pub fn new() -> Self {
        let agent = Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .allow_non_standard_methods(true)
            .timeout_global(Some(Duration::from_secs(60)))
            .user_agent("PMail")
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::Rustls)
                    .unversioned_rustls_crypto_provider(Arc::new(ring()))
                    .build(),
            )
            .build()
            .into();
        Self { agent }
    }
}

impl Transport for Ureq {
    fn send(&self, request: &Request) -> Result<Response, Error> {
        let mut builder = ureq::http::Request::builder().method(request.method).uri(&request.url);
        for (name, value) in &request.headers {
            builder = builder.header(*name, value);
        }
        let network = |e: &dyn std::fmt::Display| Error::Network(e.to_string());
        let reply = if request.body.is_empty() {
            self.agent.run(builder.body(()).map_err(|e| network(&e))?)
        } else {
            self.agent
                .run(builder.body(request.body.clone()).map_err(|e| network(&e))?)
        };
        let mut reply = reply.map_err(|e| network(&e))?;
        let headers = reply
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_ascii_lowercase(), v.to_str().ok()?.to_owned())))
            .collect();
        let body = reply
            .body_mut()
            .with_config()
            .limit(LIMIT)
            .read_to_string()
            .map_err(|e| network(&e))?;
        Ok(Response {
            status: reply.status().as_u16(),
            headers,
            body,
        })
    }
}

/// rustls's *ring* provider, deprecated for lacking post-quantum key exchange; aws-lc-rs needs cmake and a C
/// toolchain at build, which the Windows cross-build avoids (as `pmail-ews` does).
#[expect(deprecated, reason = "the only provider that builds without a C toolchain")]
fn ring() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}
