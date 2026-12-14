//! The network the lookups use, behind a trait so the orchestration runs over fakes in the tests.

use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rustls::pki_types::ServerName;
use rustls::{ClientConnection, StreamOwned};
use ureq::Agent;
use ureq::tls::{TlsConfig, TlsProvider};

use crate::{Security, probe};

/// An HTTP reply.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Reply {
    pub status: u16,
    /// The `Location` header, for a redirect that was not followed.
    pub location: Option<String>,
    /// Every `WWW-Authenticate` header.
    pub authenticate: Vec<String>,
    pub body: String,
}

/// Why an NTLM sign-in gave no reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SignInError {
    /// The server refused the user name or the password.
    Refused,
    /// The network, a status other than 200, or a server that does not speak NTLM.
    Failed(String),
}

/// What a mail server is probed for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Service {
    Imap,
    Smtp,
}

/// An NTLM sign-in: the user name and its domain, which is empty when the server is to resolve it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Credentials {
    pub username: String,
    pub domain: String,
    pub password: String,
}

/// The requests the lookups make. Each is bounded by `timeout`; the orchestration gives up on it at its own
/// deadline regardless.
pub(crate) trait Net: Send + Sync {
    /// A GET that follows redirects.
    fn get(&self, url: &str, accept: &str, timeout: Duration) -> Result<Reply, String>;
    /// An unauthenticated `text/xml` POST that does not follow redirects.
    fn post(&self, url: &str, body: &str, timeout: Duration) -> Result<Reply, String>;
    /// A `text/xml` POST signed in with NTLM; the reply's body on a 200.
    fn post_ntlm(&self, url: &str, body: &str, credentials: &Credentials) -> Result<String, SignInError>;
    /// Connects to a mail server and reads its greeting; for [`Security::StartTls`], also that it offers
    /// `STARTTLS`.
    fn probe(
        &self,
        host: &str,
        port: u16,
        service: Service,
        security: Security,
        timeout: Duration,
    ) -> Result<(), String>;
}

/// The real network: ureq over rustls with *ring*, NTLM through `pmail-ews`, and plain sockets for the probes.
pub(crate) struct Web;

impl Net for Web {
    fn get(&self, url: &str, accept: &str, timeout: Duration) -> Result<Reply, String> {
        let reply = agent()
            .get(url)
            .header("Accept", accept)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .call()
            .map_err(|e| e.to_string())?;
        Ok(read(reply))
    }

    fn post(&self, url: &str, body: &str, timeout: Duration) -> Result<Reply, String> {
        let reply = agent()
            .post(url)
            .header("Content-Type", "text/xml; charset=utf-8")
            .config()
            .timeout_global(Some(timeout))
            .max_redirects(0)
            .build()
            .send(body)
            .map_err(|e| e.to_string())?;
        Ok(read(reply))
    }

    fn post_ntlm(&self, url: &str, body: &str, credentials: &Credentials) -> Result<String, SignInError> {
        let session = pmail_ews::transport::Session::new(pmail_ews::config::Account {
            url: url.to_owned(),
            username: credentials.username.clone(),
            password: credentials.password.clone(),
            domain: credentials.domain.clone(),
        });
        match session.post_to(url, body, "text/xml; charset=utf-8") {
            Ok((200, reply)) => Ok(reply),
            Ok((status, _)) => Err(SignInError::Failed(format!("HTTP {status}"))),
            Err(pmail_ews::Error::Auth) => Err(SignInError::Refused),
            Err(other) => Err(SignInError::Failed(other.to_string())),
        }
    }

    fn probe(
        &self,
        host: &str,
        port: u16,
        service: Service,
        security: Security,
        timeout: Duration,
    ) -> Result<(), String> {
        let address = (host, port)
            .to_socket_addrs()
            .map_err(|e| e.to_string())?
            .next()
            .ok_or_else(|| format!("{host} não tem endereço"))?;
        let mut tcp = TcpStream::connect_timeout(&address, timeout).map_err(|e| e.to_string())?;
        tcp.set_read_timeout(Some(timeout)).map_err(|e| e.to_string())?;
        tcp.set_write_timeout(Some(timeout)).map_err(|e| e.to_string())?;
        match security {
            Security::Tls => {
                let name = ServerName::try_from(host.to_owned()).map_err(|e| e.to_string())?;
                let connection = ClientConnection::new(tls()?, name).map_err(|e| e.to_string())?;
                probe::greet(&mut StreamOwned::new(connection, tcp), service, false)
            }
            Security::StartTls => probe::greet(&mut tcp, service, true),
            Security::Plain => probe::greet(&mut tcp, service, false),
        }
    }
}

/// What a server may answer, at most: a configuration file is a few kilobytes.
const LIMIT: u64 = 1 << 20;

fn read(mut reply: ureq::http::Response<ureq::Body>) -> Reply {
    let header = |name: &str| -> Vec<String> {
        reply
            .headers()
            .get_all(name)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .map(str::to_owned)
            .collect()
    };
    let location = header("location").into_iter().next();
    let authenticate = header("www-authenticate");
    let status = reply.status().as_u16();
    let body = reply
        .body_mut()
        .with_config()
        .limit(LIMIT)
        .read_to_string()
        .unwrap_or_default();
    Reply {
        status,
        location,
        authenticate,
        body,
    }
}

/// An HTTPS client that hands every status back.
fn agent() -> &'static Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        Agent::config_builder()
            .http_status_as_error(false)
            .user_agent("PMail")
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::Rustls)
                    .unversioned_rustls_crypto_provider(Arc::new(ring()))
                    .build(),
            )
            .build()
            .into()
    })
}

/// The client side of a probe's TLS connection, over the web's roots.
fn tls() -> Result<Arc<rustls::ClientConfig>, String> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(config.clone());
    }
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(ring()))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(CONFIG.get_or_init(|| Arc::new(config)).clone())
}

/// rustls's *ring* provider, deprecated for lacking post-quantum key exchange. The other one, aws-lc-rs, needs
/// cmake and a C toolchain at build, which keeps the Windows cross-build simple without.
#[expect(deprecated, reason = "the only provider that builds without a C toolchain")]
fn ring() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}
