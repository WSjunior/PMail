//! A Kerberos client context for one HTTP service: the tokens of the `Authorization: Kerberos` exchange, then the
//! sealing and unsealing of the messages that follow, as Windows' SSPI does for WinRM. The KDC is reached over TCP,
//! each message preceded by its length (RFC 4120, 7.2.2).

use std::io::{Read as _, Write as _};
use std::net::{TcpStream, ToSocketAddrs as _};
use std::time::Duration;

use sspi::network_client::NetworkClient;
use sspi::{
    AuthIdentity, BufferType, ClientRequestFlags, CredentialUse, DataRepresentation, EncryptionFlags, KerberosConfig,
    NetworkProtocol, NetworkRequest, SecurityBuffer, SecurityBufferRef, SecurityStatus, Sspi as _, SspiImpl as _,
    Username,
};

use crate::{Error, Login, Result};

/// How long the KDC may take to accept the connection, and to answer.
const KDC_WAIT: Duration = Duration::from_secs(10);

/// The largest KDC reply read: a ticket with a large PAC stays well under it.
const KDC_REPLY_MAX: usize = 1 << 20;

/// What the context asks for: the server proves itself, and every message is signed and encrypted.
fn flags() -> ClientRequestFlags {
    ClientRequestFlags::MUTUAL_AUTH | ClientRequestFlags::INTEGRITY | ClientRequestFlags::CONFIDENTIALITY
}

/// One authentication to `HTTP/<server>`: the first token goes out with [`Context::start`], the server's answer
/// completes it with [`Context::finish`].
pub struct Context {
    kerberos: sspi::Kerberos,
    credentials: Option<sspi::CredentialsBuffers>,
    target: String,
    kdc: String,
}

impl Context {
    /// Asks the KDC at `kdc` (an address or name, port 88 unless given) for a ticket to `HTTP/<server>` as
    /// `login` in `realm`; the context and the token for the server.
    ///
    /// # Errors
    /// When the KDC is out of reach or refuses the login.
    pub fn start(login: &Login, realm: &str, kdc: &str, server: &str) -> Result<(Self, Vec<u8>)> {
        let kdc = if kdc.contains(':') && !kdc.contains("]:") && kdc.matches(':').count() == 1 {
            format!("tcp://{kdc}")
        } else {
            format!("tcp://{kdc}:88")
        };
        let mut kerberos =
            sspi::Kerberos::new_client_from_config(KerberosConfig::new_with_kdc_url(&kdc, "PMAIL".to_owned()))
                .map_err(|e| Error::Kerberos(e.to_string()))?;
        let principal = format!("{}@{realm}", login.user);
        let identity = AuthIdentity {
            username: Username::parse(&principal).map_err(|e| Error::Kerberos(e.to_string()))?,
            password: login.password.clone().into(),
        };
        let acquired = kerberos
            .acquire_credentials_handle()
            .with_credential_use(CredentialUse::Outbound)
            .with_auth_data(&identity.into())
            .execute(&mut kerberos)
            .map_err(|e| Error::Kerberos(e.to_string()))?;
        let mut context = Self {
            kerberos,
            credentials: acquired.credentials_handle,
            target: format!("HTTP/{server}"),
            kdc,
        };
        let token = context.step(Vec::new())?;
        Ok((context, token))
    }

    /// Takes the server's token: the context is then ready to seal and unseal.
    ///
    /// # Errors
    /// When the token does not complete the context.
    pub fn finish(&mut self, token: Vec<u8>) -> Result<()> {
        self.step(token).map(|_| ())
    }

    fn step(&mut self, input: Vec<u8>) -> Result<Vec<u8>> {
        let mut input = vec![SecurityBuffer::new(input, BufferType::Token)];
        let mut output = vec![SecurityBuffer::new(Vec::new(), BufferType::Token)];
        let mut builder = self
            .kerberos
            .initialize_security_context()
            .with_credentials_handle(&mut self.credentials)
            .with_context_requirements(flags())
            .with_target_data_representation(DataRepresentation::Native)
            .with_target_name(&self.target)
            .with_input(&mut input)
            .with_output(&mut output);
        let client = Kdc { url: self.kdc.clone() };
        let result = self
            .kerberos
            .initialize_security_context_impl(&mut builder)
            .map_err(|e| Error::Kerberos(e.to_string()))?
            .resolve_with_client(&client)
            .map_err(|e| kerberos_error(&e))?;
        match result.status {
            SecurityStatus::Ok | SecurityStatus::ContinueNeeded | SecurityStatus::CompleteNeeded => {}
            other => return Err(Error::Kerberos(format!("{other:?}"))),
        }
        Ok(output.into_iter().next().map_or_else(Vec::new, |b| b.buffer))
    }

    /// Encrypts `data` in place; the header (the token Windows puts before it) to send with it.
    ///
    /// # Errors
    /// When the context is not complete.
    pub fn seal(&mut self, data: &mut [u8]) -> Result<Vec<u8>> {
        let trailer = self
            .kerberos
            .query_context_sizes()
            .map_err(|e| Error::Kerberos(e.to_string()))?
            .security_trailer as usize;
        let mut header = vec![0; trailer];
        let mut buffers = [
            SecurityBufferRef::token_buf(&mut header),
            SecurityBufferRef::data_buf(data),
        ];
        self.kerberos
            .encrypt_message(EncryptionFlags::empty(), &mut buffers)
            .map_err(|e| Error::Kerberos(e.to_string()))?;
        Ok(header)
    }

    /// Decrypts a sealed message: its header and its data, in place.
    ///
    /// # Errors
    /// When the message does not decrypt with this context.
    pub fn unseal(&mut self, header: &mut [u8], data: &mut [u8]) -> Result<()> {
        let mut buffers = [SecurityBufferRef::token_buf(header), SecurityBufferRef::data_buf(data)];
        self.kerberos
            .decrypt_message(&mut buffers)
            .map(|_| ())
            .map_err(|e| Error::Kerberos(e.to_string()))
    }
}

/// Kerberos' reasons in the person's words, where they say what to do. A wrong password is a refusal, so it is
/// not tried again.
fn kerberos_error(error: &sspi::Error) -> Error {
    let text = error.to_string();
    if refuses(&text) {
        Error::Refused
    } else {
        Error::Kerberos(kerberos_words(&text))
    }
}

/// Whether the KDC said the password is wrong.
fn refuses(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("preauth") || lower.contains("pre-authentication")
}

fn kerberos_words(text: &str) -> String {
    let lower = text.to_lowercase();
    if lower.contains("client not found") || lower.contains("c_principal_unknown") {
        "o usuário não existe no domínio".to_owned()
    } else if lower.contains("server not found") || lower.contains("s_principal_unknown") {
        "o domínio não conhece o servidor do Exchange por esse nome".to_owned()
    } else if lower.contains("skew") {
        "o relógio desta máquina está diferente do relógio do domínio".to_owned()
    } else {
        text.to_owned()
    }
}

/// The KDC, over TCP.
struct Kdc {
    url: String,
}

impl NetworkClient for Kdc {
    fn send(&self, request: &NetworkRequest) -> sspi::Result<Vec<u8>> {
        let failed = |why: String| sspi::Error::new(sspi::ErrorKind::NoAuthenticatingAuthority, why);
        if request.protocol != NetworkProtocol::Tcp {
            return Err(failed(format!(
                "o KDC só é procurado por TCP, não por {:?}",
                request.protocol
            )));
        }
        let host = request.url.host_str().unwrap_or_default();
        let port = request.url.port().unwrap_or(88);
        let address = format!("{host}:{port}");
        let reach = |e: std::io::Error| failed(format!("{}: {e}", self.url));
        let target = (host, port)
            .to_socket_addrs()
            .map_err(reach)?
            .next()
            .ok_or_else(|| failed(format!("{address} não resolve")))?;
        let mut stream = TcpStream::connect_timeout(&target, KDC_WAIT).map_err(reach)?;
        stream.set_read_timeout(Some(KDC_WAIT)).map_err(reach)?;
        stream.set_write_timeout(Some(KDC_WAIT)).map_err(reach)?;
        // The request already starts with its length, as the TCP transport wants.
        stream.write_all(&request.data).map_err(reach)?;
        let mut length = [0; 4];
        stream.read_exact(&mut length).map_err(reach)?;
        let size = u32::from_be_bytes(length) as usize;
        if size > KDC_REPLY_MAX {
            return Err(failed(format!("o KDC respondeu {size} bytes")));
        }
        let mut reply = vec![0; size];
        stream.read_exact(&mut reply).map_err(reach)?;
        // sspi reads the reply with its length in front, as it wrote the request.
        let mut framed = length.to_vec();
        framed.extend_from_slice(&reply);
        Ok(framed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_password_should_be_a_refusal() {
        assert!(refuses(
            "KDC_ERR_PREAUTH_FAILED: Pre-authentication information was invalid"
        ));
        assert!(!refuses(
            "KDC_ERR_C_PRINCIPAL_UNKNOWN: Client not found in Kerberos database"
        ));
    }
}
