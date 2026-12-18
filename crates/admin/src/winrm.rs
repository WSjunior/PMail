//! WinRM to Exchange's `/PowerShell/` endpoint, as Windows' own client speaks it over HTTP: the first request
//! carries the Kerberos token with an empty body, and every message after it goes on the same connection sealed with
//! the context, in the `multipart/encrypted` form of MS-WSMV (2.2.9.1). The server keys its session to the
//! `MS-WSMAN` cookie and to the `SessionId` header, so both go with every message. Over HTTPS the messages go as they
//! are, the connection being encrypted already.
//!
//! [`Shell`] carries PowerShell remoting's fragments over it: Create, Send, Receive, Command, Signal and Delete on the
//! Exchange resource URI.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use uuid::Uuid;

use crate::kerberos::Context;
use crate::{Error, Login, Result};

/// The resource URI of Exchange's PowerShell.
pub const EXCHANGE_URI: &str = "http://schemas.microsoft.com/powershell/Microsoft.Exchange";

const NAMESPACES: &str = concat!(
    r#"xmlns:s="http://www.w3.org/2003/05/soap-envelope" "#,
    r#"xmlns:wsa="http://schemas.xmlsoap.org/ws/2004/08/addressing" "#,
    r#"xmlns:wsman="http://schemas.dmtf.org/wbem/wsman/1/wsman.xsd" "#,
    r#"xmlns:wsmv="http://schemas.microsoft.com/wbem/wsman/1/wsman.xsd" "#,
    r#"xmlns:rsp="http://schemas.microsoft.com/wbem/wsman/1/windows/shell""#
);

const SHELL: &str = "http://schemas.microsoft.com/wbem/wsman/1/windows/shell";
const ACTION_CREATE: &str = "http://schemas.xmlsoap.org/ws/2004/09/transfer/Create";
const ACTION_DELETE: &str = "http://schemas.xmlsoap.org/ws/2004/09/transfer/Delete";
const SIGNAL_TERMINATE: &str = "http://schemas.microsoft.com/wbem/wsman/1/windows/shell/signal/terminate";

/// The boundary of a sealed message's parts.
const BOUNDARY: &str = "Encrypted Boundary";
const SEALED_TYPE: &str = "application/HTTP-Kerberos-session-encrypted";

/// How long the server holds a Receive open waiting for output, and how long this side waits for any answer.
const OPERATION_TIMEOUT: &str = "PT20S";
const HTTP_TIMEOUT: Duration = Duration::from_secs(90);

/// How many Receives in a row may come back with nothing before a command is given up: twenty minutes.
const QUIET_RECEIVES: u32 = 60;

/// WS-Man's fault code for a Receive that timed out with no output: ask again.
const TIMED_OUT: &str = "2150858793";

/// The HTTP side: one keep-alive connection, its Kerberos context, the server's cookies and the session id.
pub struct Connection {
    agent: ureq::Agent,
    /// Where requests are posted.
    endpoint: String,
    /// The server's name: the `Host` header, the Kerberos service and the `To` of each message.
    server: String,
    to: String,
    sealed: bool,
    login: Login,
    realm: String,
    kdc: String,
    session: String,
    state: Mutex<State>,
    /// The login was refused: no more tries with it, which would lock the account out.
    refused: AtomicBool,
}

#[derive(Default)]
struct State {
    context: Option<Context>,
    cookies: Vec<(String, String)>,
}

impl Connection {
    /// A connection to the PowerShell at `endpoint` on `server`, signing in as `login` in `realm` through `kdc`.
    #[must_use]
    pub fn new(endpoint: &str, server: &str, login: Login, realm: &str, kdc: &str) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(HTTP_TIMEOUT))
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::Rustls)
                    .unversioned_rustls_crypto_provider(Arc::new(crate::ring()))
                    .build(),
            )
            .build()
            .into();
        let sealed = !endpoint.trim().to_ascii_lowercase().starts_with("https:");
        Self {
            agent,
            endpoint: endpoint.trim().to_owned(),
            server: server.trim().to_owned(),
            to: format!(
                "{}://{}/PowerShell/",
                if sealed { "http" } else { "https" },
                server.trim()
            ),
            sealed,
            login,
            realm: realm.to_owned(),
            kdc: kdc.to_owned(),
            session: Uuid::new_v4().to_string().to_uppercase(),
            state: Mutex::new(State::default()),
            refused: AtomicBool::new(false),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The header of a message with `action`, to `shell` when it is for one, with `options`.
    #[must_use]
    pub fn header(&self, action: &str, shell: Option<&str>, options: &[(&str, &str)]) -> String {
        header(
            &self.to,
            action,
            shell,
            options,
            &self.session,
            &Uuid::new_v4().to_string(),
        )
    }

    /// Posts `envelope` and answers the reply's envelope. Signs in first when the connection has no context, and
    /// again once when the server forgot it.
    ///
    /// # Errors
    /// When the server is out of reach, refuses the login, or answers a fault.
    pub fn post(&self, envelope: &str) -> Result<String> {
        if self.state().context.is_none() && self.sealed {
            self.authenticate()?;
        }
        match self.exchange(envelope) {
            Err(Error::Refused) => {
                self.authenticate()?;
                self.exchange(envelope)
            }
            other => other,
        }
    }

    /// Signs in, once a refusal has not been heard: after one, every call is refused here.
    fn authenticate(&self) -> Result<()> {
        if self.refused.load(Ordering::Acquire) {
            return Err(Error::Refused);
        }
        let signed = self.sign_in();
        if matches!(signed, Err(Error::Refused)) {
            self.refused.store(true, Ordering::Release);
        }
        signed
    }

    /// Signs in: the first token with an empty body, then the server's token completes the context. A sealed
    /// connection needs that token: without it the server never proved who it is.
    fn sign_in(&self) -> Result<()> {
        let (mut context, token) = Context::start(&self.login, &self.realm, &self.kdc, &self.server)?;
        let mut reply = self
            .request()
            .header("Authorization", format!("Kerberos {}", B64.encode(token)))
            .header("Content-Type", "application/soap+xml;charset=UTF-8")
            .send(&[][..])
            .map_err(|e| Error::network(&self.endpoint, e))?;
        self.keep_cookies(&reply);
        let status = reply.status().as_u16();
        let answer = reply
            .headers()
            .get_all("www-authenticate")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|v| v.strip_prefix("Kerberos ").map(str::to_owned));
        let _ = reply.body_mut().read_to_vec();
        if status == 401 && answer.is_none() {
            return Err(Error::Refused);
        }
        if !(200..300).contains(&status) && status != 401 {
            return Err(Error::Reply(format!(
                "HTTP {status} ao entrar no PowerShell do Exchange"
            )));
        }
        match answer {
            Some(answer) => {
                let token = B64
                    .decode(answer.trim())
                    .map_err(|e| Error::Reply(format!("token do servidor: {e}")))?;
                context.finish(token)?;
            }
            None if self.sealed => {
                return Err(Error::Kerberos(
                    "o servidor do Exchange não confirmou quem ele é".into(),
                ));
            }
            None => {}
        }
        self.state().context = Some(context);
        Ok(())
    }

    /// A POST to the endpoint with the headers every request carries.
    fn request(&self) -> ureq::RequestBuilder<ureq::typestate::WithBody> {
        let cookies = self
            .state()
            .cookies
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ");
        let mut request = self
            .agent
            .post(&self.endpoint)
            .header("Host", &self.server)
            .header("Accept-Encoding", "identity")
            .header("User-Agent", "Microsoft WinRM Client");
        if !cookies.is_empty() {
            request = request.header("Cookie", cookies);
        }
        request
    }

    fn keep_cookies(&self, reply: &ureq::http::Response<ureq::Body>) {
        let mut state = self.state();
        for value in reply.headers().get_all("set-cookie") {
            let Ok(value) = value.to_str() else { continue };
            let pair = value.split(';').next().unwrap_or_default();
            if let Some((name, value)) = pair.split_once('=') {
                let name = name.trim().to_owned();
                state.cookies.retain(|(k, _)| *k != name);
                state.cookies.push((name, value.trim().to_owned()));
            }
        }
    }

    /// One request and its reply, sealed when the connection is plain HTTP.
    fn exchange(&self, envelope: &str) -> Result<String> {
        let (body, content_type) = if self.sealed {
            let mut state = self.state();
            let context = state.context.as_mut().ok_or(Error::Refused)?;
            let mut data = envelope.as_bytes().to_vec();
            let header = context.seal(&mut data)?;
            (
                sealed_body(&header, &data, envelope.len()),
                format!("multipart/encrypted;protocol=\"{SEALED_TYPE}\";boundary=\"{BOUNDARY}\""),
            )
        } else {
            (
                envelope.as_bytes().to_vec(),
                "application/soap+xml;charset=UTF-8".to_owned(),
            )
        };
        let mut reply = self
            .request()
            .header("Content-Type", content_type)
            .send(&body[..])
            .map_err(|e| Error::network(&self.endpoint, e))?;
        self.keep_cookies(&reply);
        let status = reply.status().as_u16();
        let raw = reply
            .body_mut()
            .with_config()
            .limit(64 * 1024 * 1024)
            .read_to_vec()
            .map_err(|e| Error::network(&self.endpoint, e))?;
        if status == 401 {
            self.state().context = None;
            return Err(Error::Refused);
        }
        let sealed_reply = find(&raw, b"application/octet-stream").is_some();
        let text = if raw.is_empty() {
            String::new()
        } else if self.sealed && sealed_reply {
            let mut state = self.state();
            let context = state.context.as_mut().ok_or(Error::Refused)?;
            unseal_body(&raw, context)?
        } else if self.sealed && (200..300).contains(&status) {
            // On plain HTTP only the seal proves the answer came from the server signed in to.
            return Err(Error::Reply(
                "o Exchange respondeu sem cifra numa conexão cifrada".into(),
            ));
        } else {
            decode_text(&raw, &String::from_utf8_lossy(&raw[..raw.len().min(200)]))
        };
        if (200..300).contains(&status) {
            return Ok(text);
        }
        Err(fault(status, &text))
    }
}

/// The body of a sealed message: the original's type and length, then the header's length, the header and the
/// encrypted data.
#[must_use]
pub fn sealed_body(header: &[u8], data: &[u8], plain_length: usize) -> Vec<u8> {
    let mut body = format!(
        "--{BOUNDARY}\r\n\tContent-Type: {SEALED_TYPE}\r\n\tOriginalContent: \
         type=application/soap+xml;charset=UTF-8;Length={plain_length}\r\n--{BOUNDARY}\r\n\tContent-Type: \
         application/octet-stream\r\n"
    )
    .into_bytes();
    let header_length = u32::try_from(header.len()).unwrap_or(u32::MAX);
    body.extend_from_slice(&header_length.to_le_bytes());
    body.extend_from_slice(header);
    body.extend_from_slice(data);
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    body
}

/// The sealed part of a reply: its header and data, after the octet-stream part's headers. The data is as long as
/// the original the first part names (`Length=`): the bytes before the closing boundary may end in a dash or a space
/// of their own. Without that length, the closing boundary (which the server writes `-- Encrypted Boundary--`) ends
/// it.
///
/// # Errors
/// When the reply is not a sealed message.
pub fn sealed_part(raw: &[u8]) -> Result<(&[u8], Vec<u8>, Vec<u8>)> {
    let marker = b"application/octet-stream\r\n";
    let start = find(raw, marker).ok_or_else(|| Error::Reply("resposta sem a parte cifrada".into()))? + marker.len();
    let headers = &raw[..start];
    let rest = &raw[start..];
    if rest.len() < 4 {
        return Err(Error::Reply("resposta cifrada curta demais".into()));
    }
    let header_length = u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
    let data_start = 4 + header_length;
    let data_end = if let Some(length) = original_length(headers) {
        data_start + length
    } else {
        let closing = format!("{BOUNDARY}--");
        let mut end = rfind(rest, closing.as_bytes()).ok_or_else(|| Error::Reply("resposta cifrada sem fim".into()))?;
        for prefix in [&b"-- "[..], b"--"] {
            if rest[..end].ends_with(prefix) {
                end -= prefix.len();
                break;
            }
        }
        end
    };
    if data_end > rest.len() || data_start > data_end {
        return Err(Error::Reply("a resposta cifrada é menor do que diz".into()));
    }
    Ok((
        headers,
        rest[4..data_start].to_vec(),
        rest[data_start..data_end].to_vec(),
    ))
}

/// The `Length=` of the original a sealed message carries.
fn original_length(headers: &[u8]) -> Option<usize> {
    let text = String::from_utf8_lossy(headers);
    let at = text.find("Length=")? + "Length=".len();
    let digits: String = text[at..].chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn unseal_body(raw: &[u8], context: &mut Context) -> Result<String> {
    let (headers, mut header, mut data) = sealed_part(raw)?;
    context.unseal(&mut header, &mut data)?;
    Ok(decode_text(&data, &String::from_utf8_lossy(headers)))
}

/// Text in the charset its part's headers name: UTF-16 (little-endian, the byte-order mark dropped) or UTF-8.
#[must_use]
pub fn decode_text(data: &[u8], headers: &str) -> String {
    let utf16 = headers.to_ascii_lowercase().contains("charset=utf-16") || data.starts_with(&[0xff, 0xfe]);
    if utf16 {
        let units: Vec<u16> = data.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        String::from_utf16_lossy(&units)
            .trim_start_matches('\u{feff}')
            .to_owned()
    } else {
        String::from_utf8_lossy(data).trim_start_matches('\u{feff}').to_owned()
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

/// A message's header: addressing, the action, the session, the shell it is for and its options.
#[must_use]
pub fn header(
    to: &str,
    action: &str,
    shell: Option<&str>,
    options: &[(&str, &str)],
    session: &str,
    id: &str,
) -> String {
    let selector = shell.map_or_else(String::new, |s| {
        format!(
            r#"<wsman:SelectorSet><wsman:Selector Name="ShellId">{}</wsman:Selector></wsman:SelectorSet>"#,
            escape(s)
        )
    });
    let options = if options.is_empty() {
        String::new()
    } else {
        let mut items = String::new();
        for (name, value) in options {
            let must = if *name == "protocolversion" {
                r#" MustComply="true""#
            } else {
                ""
            };
            let _ = write!(
                items,
                r#"<wsman:Option Name="{name}"{must}>{}</wsman:Option>"#,
                escape(value)
            );
        }
        format!(r#"<wsman:OptionSet s:mustUnderstand="true">{items}</wsman:OptionSet>"#)
    };
    format!(
        "<s:Header><wsa:To>{to}</wsa:To><wsman:ResourceURI \
         s:mustUnderstand=\"true\">{EXCHANGE_URI}</wsman:ResourceURI><wsa:ReplyTo><wsa:Address \
         s:mustUnderstand=\"true\">http://schemas.xmlsoap.org/ws/2004/08/addressing/role/anonymous</wsa:Address>\
         </wsa:ReplyTo><wsa:Action s:mustUnderstand=\"true\">{action}</wsa:Action><wsman:MaxEnvelopeSize \
         s:mustUnderstand=\"true\">512000</wsman:MaxEnvelopeSize><wsa:MessageID>uuid:{}</wsa:MessageID>\
         <wsman:Locale xml:lang=\"en-US\" s:mustUnderstand=\"false\"/><wsmv:DataLocale xml:lang=\"pt-BR\" \
         s:mustUnderstand=\"false\"/><wsman:OperationTimeout>{OPERATION_TIMEOUT}</wsman:OperationTimeout>\
         <wsmv:SessionId s:mustUnderstand=\"false\">uuid:{session}</wsmv:SessionId>{selector}{options}</s:Header>",
        id.to_uppercase()
    )
}

/// A whole message: the header and the body.
#[must_use]
pub fn envelope(header: &str, body: &str) -> String {
    format!("<s:Envelope {NAMESPACES}>{header}<s:Body>{body}</s:Body></s:Envelope>")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A fault reply as an error: an expired shell, Exchange's own message, or the HTTP status.
#[must_use]
pub fn fault(status: u16, text: &str) -> Error {
    let Ok(document) = roxmltree::Document::parse(text) else {
        return Error::Reply(format!("HTTP {status}"));
    };
    let named = |name: &str| {
        document
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == name)
    };
    let code = named("WSManFault")
        .and_then(|n| n.attribute("Code"))
        .unwrap_or_default()
        .to_owned();
    let message = named("Message")
        .map(|n| {
            n.descendants()
                .filter(roxmltree::Node::is_text)
                .filter_map(|t| t.text())
                .collect::<String>()
        })
        .filter(|m| !m.trim().is_empty())
        .or_else(|| named("Text").and_then(|n| n.text()).map(str::to_owned))
        .unwrap_or_default();
    let message = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let subcode = named("Subcode")
        .and_then(|n| n.descendants().find_map(|t| t.text()))
        .unwrap_or_default();
    if code == TIMED_OUT || subcode.ends_with("TimedOut") {
        return Error::Reply(TIMED_OUT.to_owned());
    }
    if subcode.ends_with("InvalidSelectors") || message.contains("InvalidShellID") || message.contains("ShellId") {
        return Error::ShellGone;
    }
    if message.is_empty() {
        Error::Reply(format!("HTTP {status}"))
    } else {
        Error::Exchange(message)
    }
}

fn timed_out(error: &Error) -> bool {
    matches!(error, Error::Reply(code) if code == TIMED_OUT)
}

/// The shell id the server gave a Create, which may differ from the one asked for.
#[must_use]
pub fn shell_id(reply: &str) -> Option<String> {
    let document = roxmltree::Document::parse(reply).ok()?;
    document
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "ShellId")
        .and_then(|n| n.text())
        .map(|t| t.trim().to_owned())
}

/// The output a Receive brought, its streams' base64 joined in order.
///
/// # Errors
/// When the reply is not XML or a stream not base64.
pub fn streams(reply: &str) -> Result<Vec<u8>> {
    if reply.trim().is_empty() {
        return Ok(Vec::new());
    }
    let document = roxmltree::Document::parse(reply).map_err(|e| Error::Reply(e.to_string()))?;
    let mut out = Vec::new();
    for node in document
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "Stream" && n.tag_name().namespace() == Some(SHELL))
    {
        if let Some(text) = node.text().map(str::trim).filter(|t| !t.is_empty()) {
            out.extend(B64.decode(text).map_err(|e| Error::Reply(e.to_string()))?);
        }
    }
    Ok(out)
}

/// The Create that opens a shell carrying PowerShell's opening fragments.
#[must_use]
pub fn create_body(shell: &str, fragments: &[u8]) -> String {
    format!(
        r#"<rsp:Shell ShellId="{shell}"><rsp:InputStreams>stdin pr</rsp:InputStreams><rsp:OutputStreams>stdout</rsp:OutputStreams><creationXml xmlns="http://schemas.microsoft.com/powershell">{}</creationXml></rsp:Shell>"#,
        B64.encode(fragments)
    )
}

/// The Send of fragments to the shell (`command` none) or to a command's input.
#[must_use]
pub fn send_body(command: Option<&str>, fragments: &[u8]) -> String {
    let command = command.map_or_else(String::new, |c| format!(r#" CommandId="{c}""#));
    format!(
        r#"<rsp:Send><rsp:Stream Name="stdin"{command}>{}</rsp:Stream></rsp:Send>"#,
        B64.encode(fragments)
    )
}

/// The Receive of the shell's output (`command` none) or a command's.
#[must_use]
pub fn receive_body(command: Option<&str>) -> String {
    let command = command.map_or_else(String::new, |c| format!(r#" CommandId="{c}""#));
    format!(r"<rsp:Receive><rsp:DesiredStream{command}>stdout</rsp:DesiredStream></rsp:Receive>")
}

/// The Command that starts a pipeline: its id, and its first fragments as the argument.
#[must_use]
pub fn command_body(command: &str, fragments: &[u8]) -> String {
    format!(
        r#"<rsp:CommandLine CommandId="{command}"><rsp:Command></rsp:Command><rsp:Arguments>{}</rsp:Arguments></rsp:CommandLine>"#,
        B64.encode(fragments)
    )
}

/// The Signal that ends a command.
#[must_use]
pub fn terminate_body(command: &str) -> String {
    format!(r#"<rsp:Signal CommandId="{command}"><rsp:Code>{SIGNAL_TERMINATE}</rsp:Code></rsp:Signal>"#)
}

/// A remote shell on the connection, carrying a runspace pool's fragments.
pub struct Shell {
    connection: Arc<Connection>,
    id: String,
    /// The pipeline whose output is being received, when one runs.
    command: Option<String>,
    /// The transport's last failure, kept whole: psrp-rs carries only words.
    failure: Arc<Mutex<Option<Error>>>,
}

impl Shell {
    /// Opens a shell for the runspace pool `pool`, with its opening `fragments`.
    ///
    /// # Errors
    /// When the server refuses the shell.
    pub fn open(
        connection: Arc<Connection>,
        pool: Uuid,
        fragments: &[u8],
        failure: Arc<Mutex<Option<Error>>>,
    ) -> Result<Self> {
        let asked = pool.to_string().to_uppercase();
        let header = connection.header(ACTION_CREATE, None, &[("protocolversion", "2.3")]);
        let reply = connection.post(&envelope(&header, &create_body(&asked, fragments)))?;
        let id = shell_id(&reply).unwrap_or(asked);
        Ok(Self {
            connection,
            id,
            command: None,
            failure,
        })
    }

    fn post(&self, action: &str, options: &[(&str, &str)], body: &str) -> psrp_rs::Result<String> {
        let header = self
            .connection
            .header(&format!("{SHELL}/{action}"), Some(&self.id), options);
        self.connection
            .post(&envelope(&header, body))
            .map_err(|error| self.failed(error))
    }

    fn failed(&self, error: Error) -> psrp_rs::PsrpError {
        let words = error.to_string();
        *self.failure.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
        psrp_rs::PsrpError::Protocol(words)
    }
}

#[async_trait::async_trait]
impl psrp_rs::PsrpTransport for Shell {
    async fn send_fragment(&self, bytes: &[u8]) -> psrp_rs::Result<()> {
        self.post("Send", &[], &send_body(None, bytes)).map(|_| ())
    }

    async fn send_pipeline_fragment(&mut self, bytes: &[u8], pipeline: Uuid) -> psrp_rs::Result<()> {
        if pipeline.is_nil() {
            return self.send_fragment(bytes).await;
        }
        let command = pipeline.to_string().to_uppercase();
        self.post("Send", &[], &send_body(Some(&command), bytes)).map(|_| ())
    }

    async fn recv_chunk(&mut self) -> psrp_rs::Result<Vec<u8>> {
        let mut quiet = 0;
        loop {
            let header = self.connection.header(
                &format!("{SHELL}/Receive"),
                Some(&self.id),
                &[("WSMAN_CMDSHELL_OPTION_KEEPALIVE", "True")],
            );
            let body = receive_body(self.command.as_deref());
            match self.connection.post(&envelope(&header, &body)) {
                Ok(reply) => {
                    let out = streams(&reply).map_err(|e| self.failed(e))?;
                    if !out.is_empty() {
                        return Ok(out);
                    }
                }
                Err(error) if timed_out(&error) => {}
                Err(error) => return Err(self.failed(error)),
            }
            quiet += 1;
            if quiet >= QUIET_RECEIVES {
                return Err(self.failed(Error::Exchange(
                    "o Exchange não respondeu ao comando em vinte minutos".into(),
                )));
            }
        }
    }

    async fn signal_stop(&self) -> psrp_rs::Result<()> {
        Ok(())
    }

    async fn close_shell(&mut self) -> psrp_rs::Result<()> {
        let header = self.connection.header(ACTION_DELETE, Some(&self.id), &[]);
        self.connection
            .post(&envelope(&header, ""))
            .map(|_| ())
            .map_err(|e| self.failed(e))
    }

    async fn execute_pipeline(&mut self, bytes: &[u8], pipeline: Uuid) -> psrp_rs::Result<()> {
        let command = pipeline.to_string().to_uppercase();
        self.post("Command", &[], &command_body(&command, bytes))?;
        self.command = Some(command);
        Ok(())
    }

    fn pipeline_has_its_own_stream(&self) -> bool {
        true
    }

    async fn close_pipeline(&mut self, pipeline: Uuid) -> psrp_rs::Result<()> {
        let command = pipeline.to_string().to_uppercase();
        if self.command.as_deref() == Some(command.as_str()) {
            self.command = None;
        }
        // The command is over: ending it frees it on the server, and a failure here changes nothing.
        let _ = self.post("Signal", &[], &terminate_body(&command));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sealed_body_reads_back_as_its_header_and_data() {
        let body = sealed_body(b"HEAD", b"DATA", 4);
        // The server ends its replies with a space between the dashes.
        let mut reply = body[..body.len() - format!("--{BOUNDARY}--\r\n").len()].to_vec();
        reply.extend_from_slice(format!("-- {BOUNDARY}--\r\n").as_bytes());
        let (_, header, data) = sealed_part(&reply).unwrap();
        assert_eq!((header.as_slice(), data.as_slice()), (&b"HEAD"[..], &b"DATA"[..]));
    }

    #[test]
    fn data_ending_in_a_dash_keeps_it() {
        let body = sealed_body(b"HEAD", b"DATA- ", 6);
        let mut reply = body[..body.len() - format!("--{BOUNDARY}--\r\n").len()].to_vec();
        reply.extend_from_slice(format!("-- {BOUNDARY}--\r\n").as_bytes());
        let (_, _, data) = sealed_part(&reply).unwrap();
        assert_eq!(data, b"DATA- ");
    }

    #[test]
    fn a_sealed_body_says_the_length_of_what_it_carries() {
        let body = String::from_utf8_lossy(&sealed_body(b"H", b"D", 1234)).into_owned();
        assert!(body.contains("Length=1234"), "{body}");
    }

    #[test]
    fn utf16_text_is_read_without_its_byte_order_mark() {
        let data: Vec<u8> = "\u{feff}<a/>".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(
            decode_text(&data, "Content-Type: application/soap+xml;charset=UTF-16"),
            "<a/>"
        );
    }

    #[test]
    fn the_header_names_the_shell_and_the_session() {
        let header = header(
            "http://ex/PowerShell/",
            "act",
            Some("S1"),
            &[("protocolversion", "2.3")],
            "SESS",
            "m1",
        );
        assert!(
            header.contains(r#"<wsman:Selector Name="ShellId">S1</wsman:Selector>"#),
            "{header}"
        );
        assert!(header.contains("uuid:SESS</wsmv:SessionId>"), "{header}");
        assert!(
            header.contains(r#"Name="protocolversion" MustComply="true">2.3<"#),
            "{header}"
        );
    }

    #[test]
    fn the_shell_id_comes_from_the_create_reply() {
        let reply = r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:rsp="http://schemas.microsoft.com/wbem/wsman/1/windows/shell"><s:Body><rsp:Shell><rsp:ShellId>ABC</rsp:ShellId></rsp:Shell></s:Body></s:Envelope>"#;
        assert_eq!(shell_id(reply).as_deref(), Some("ABC"));
    }

    #[test]
    fn a_receive_brings_its_streams_in_order() {
        let reply = format!(
            r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:rsp="{SHELL}"><s:Body><rsp:ReceiveResponse><rsp:Stream Name="stdout">{}</rsp:Stream><rsp:Stream Name="stdout">{}</rsp:Stream><rsp:Stream Name="stdout" End="true"></rsp:Stream></rsp:ReceiveResponse></s:Body></s:Envelope>"#,
            B64.encode("ab"),
            B64.encode("cd")
        );
        assert_eq!(streams(&reply).unwrap(), b"abcd");
    }

    fn fault_reply(code: &str, subcode: &str, message: &str) -> String {
        format!(
            r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:w="http://schemas.dmtf.org/wbem/wsman/1/wsman.xsd" xmlns:f="http://schemas.microsoft.com/wbem/wsman/1/wsmanfault"><s:Body><s:Fault><s:Code><s:Value>s:Receiver</s:Value><s:Subcode><s:Value>{subcode}</s:Value></s:Subcode></s:Code><s:Reason><s:Text xml:lang="">x</s:Text></s:Reason><s:Detail><f:WSManFault Code="{code}"><f:Message>{message}</f:Message></f:WSManFault></s:Detail></s:Fault></s:Body></s:Envelope>"#
        )
    }

    #[test]
    fn a_receive_that_timed_out_is_asked_again() {
        assert!(timed_out(&fault(
            500,
            &fault_reply(TIMED_OUT, "w:TimedOut", "The operation timed out.")
        )));
    }

    #[test]
    fn an_unknown_shell_means_it_expired() {
        assert_eq!(
            fault(
                500,
                &fault_reply(
                    "2150858843",
                    "w:InvalidSelectors",
                    "The request for the Windows Remote Shell with ShellId X failed"
                )
            ),
            Error::ShellGone
        );
    }

    #[test]
    fn exchange_s_own_words_come_through() {
        assert_eq!(
            fault(500, &fault_reply("5", "w:AccessDenied", "Access is denied.")),
            Error::Exchange("Access is denied.".into())
        );
    }
}
