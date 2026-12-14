//! The byte stream under an IMAP session: TCP, TLS from the first byte or after `STARTTLS`, all behind one type the
//! `imap` crate drives (and the tests replace with a scripted server).

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crate::{Error, Security, Server};

/// How long a read or a write may hang before the connection counts as dropped.
const PATIENCE: Duration = Duration::from_secs(60);

/// A connection's stream, whatever carries it.
pub(crate) trait Link: Read + Write + Send {
    fn set_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()>;
}

impl Link for TcpStream {
    fn set_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.set_read_timeout(timeout)
    }
}

type TlsStream = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

impl Link for TlsStream {
    fn set_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.sock.set_read_timeout(timeout)
    }
}

/// The stream an IMAP session runs on. A read timeout the `imap` crate lifts (after IDLE) falls back to the
/// stream's usual one.
pub struct Wire {
    link: Box<dyn Link>,
    usual: Option<Duration>,
}

impl Wire {
    pub(crate) fn new(link: Box<dyn Link>) -> Self {
        Self { link, usual: None }
    }
}

impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.link.read(buf)
    }
}

impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.link.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.link.flush()
    }
}

impl imap::extensions::idle::SetReadTimeout for Wire {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> imap::Result<()> {
        self.link.set_timeout(timeout.or(self.usual)).map_err(imap::Error::Io)
    }
}

/// rustls's *ring* provider, deprecated for lacking post-quantum key exchange. The other one, aws-lc-rs, needs
/// cmake and a C toolchain at build, which keeps the Windows cross-build simple without.
#[expect(deprecated, reason = "the only provider that builds without a C toolchain")]
fn ring() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// The client side of a TLS connection, built once, over the web's roots.
fn tls() -> Result<Arc<rustls::ClientConfig>, Error> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(config.clone());
    }
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(ring()))
        .with_safe_default_protocol_versions()
        .map_err(|e| Error::Network(e.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(CONFIG.get_or_init(|| Arc::new(config)).clone())
}

fn wrap(host: &str, tcp: TcpStream) -> Result<TlsStream, Error> {
    let name = rustls::pki_types::ServerName::try_from(host.to_owned()).map_err(|e| Error::Network(e.to_string()))?;
    let tls = rustls::ClientConnection::new(tls()?, name).map_err(|e| Error::Network(e.to_string()))?;
    Ok(rustls::StreamOwned::new(tls, tcp))
}

/// A connection to `server`, and whether its greeting was already read (it was, when `STARTTLS` came first).
pub(crate) fn connect(server: &Server) -> Result<(Wire, bool), Error> {
    let failed = |e: io::Error| Error::Network(format!("{}: {e}", server.host));
    let tcp = TcpStream::connect((server.host.as_str(), server.port)).map_err(failed)?;
    tcp.set_read_timeout(Some(PATIENCE))
        .and_then(|()| tcp.set_write_timeout(Some(PATIENCE)))
        .map_err(failed)?;
    let (link, greeted): (Box<dyn Link>, bool) = match server.security {
        Security::Tls => (Box::new(wrap(&server.host, tcp)?), false),
        Security::Plain => (Box::new(tcp), false),
        Security::StartTls => {
            starttls(&tcp).map_err(failed)?;
            (Box::new(wrap(&server.host, tcp)?), true)
        }
    };
    let wire = Wire {
        usual: Some(PATIENCE),
        ..Wire::new(link)
    };
    Ok((wire, greeted))
}

/// Reads the greeting and asks for TLS, in the clear; the server answers before the handshake starts.
fn starttls(tcp: &TcpStream) -> io::Result<()> {
    let mut reader = BufReader::new(tcp);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut writer = tcp;
    writer.write_all(b"s0 STARTTLS\r\n")?;
    writer.flush()?;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if let Some(status) = line.strip_prefix("s0 ") {
            return if status.to_ascii_uppercase().starts_with("OK") {
                Ok(())
            } else {
                Err(io::Error::other(format!("STARTTLS: {}", status.trim())))
            };
        }
    }
}
