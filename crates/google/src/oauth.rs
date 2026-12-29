//! Signing in with Google in the browser, as Google asks an installed app to: PMail opens Google's page with a PKCE
//! challenge, the browser hands the code back to a one-shot server on the loopback address, and the code with its
//! verifier buys an access token (an hour) and a refresh token (until the person revokes it).
//!
//! The client's id and secret are an installed app's, which Google does not treat as confidential: they are built
//! in (`PMAIL_GOOGLE_CLIENT_ID` and `PMAIL_GOOGLE_CLIENT_SECRET` at build time) or read from the JSON file Google
//! hands out, put at [`client_path`], so a fork signs in with its own.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::rand::{SecureRandom as _, SystemRandom};
use serde::Deserialize;

use crate::Error;

const AUTHORIZE: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub(crate) const TOKEN: &str = "https://oauth2.googleapis.com/token";

/// Reading and changing every Gmail message (IMAP and SMTP accept no narrower scope) and the calendars.
pub const MAIL: &str = "https://mail.google.com/";
pub const CALENDAR: &str = "https://www.googleapis.com/auth/calendar";
/// The contacts, over `CardDAV`.
pub const CONTACTS: &str = "https://www.googleapis.com/auth/carddav";
/// Creating and removing Gmail's filters, which [`MAIL`] only lists.
pub const FILTERS: &str = "https://www.googleapis.com/auth/gmail.settings.basic";
const SCOPES: [&str; 6] = ["openid", "email", MAIL, CALENDAR, CONTACTS, FILTERS];

/// The page the browser shows once it has handed the code over.
const DONE_PAGE: &str = "<!doctype html><html lang=\"pt-BR\"><meta charset=\"utf-8\"><title>PMail</title>\
<body style=\"font:16px system-ui,sans-serif;margin:15vh auto;max-width:28em;text-align:center;color:#253042\">\
<h1 style=\"font-size:22px\">Conta Google conectada</h1><p>Pode fechar esta aba e voltar ao PMail.</p></body></html>";
const REFUSED_PAGE: &str = "<!doctype html><html lang=\"pt-BR\"><meta charset=\"utf-8\"><title>PMail</title>\
<body style=\"font:16px system-ui,sans-serif;margin:15vh auto;max-width:28em;text-align:center;color:#253042\">\
<h1 style=\"font-size:22px\">O login não terminou</h1><p>Volte ao PMail e tente de novo.</p></body></html>";

/// The OAuth client PMail signs in as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub id: String,
    pub secret: String,
}

impl App {
    /// The client in the JSON file Google's console hands out for a desktop app.
    ///
    /// # Errors
    /// [`Error::Config`] when it is not that file.
    pub fn from_json(json: &str) -> Result<Self, Error> {
        #[derive(Deserialize)]
        struct File {
            installed: Installed,
        }
        #[derive(Deserialize)]
        struct Installed {
            client_id: String,
            client_secret: String,
        }
        let file: File = serde_json::from_str(json)
            .map_err(|e| Error::Config(format!("o JSON do client não é o do Google: {e}")))?;
        Ok(Self {
            id: file.installed.client_id,
            secret: file.installed.client_secret,
        })
    }

    /// The client file at [`client_path`], else the one built in.
    ///
    /// # Errors
    /// [`Error::NoClient`] with neither, [`Error::Config`] for a file that does not read.
    pub fn find() -> Result<Self, Error> {
        let path = client_path();
        if let Some(path) = &path
            && path.exists()
        {
            let json =
                std::fs::read_to_string(path).map_err(|e| Error::Config(format!("não li {}: {e}", path.display())))?;
            return Self::from_json(&json);
        }
        match (
            option_env!("PMAIL_GOOGLE_CLIENT_ID"),
            option_env!("PMAIL_GOOGLE_CLIENT_SECRET"),
        ) {
            (Some(id), Some(secret)) if !id.is_empty() && !secret.is_empty() => Ok(Self {
                id: id.to_owned(),
                secret: secret.to_owned(),
            }),
            _ => Err(Error::NoClient(
                path.map_or_else(|| "google-client.json".into(), |p| p.display().to_string()),
            )),
        }
    }
}

/// PMail's settings folder: `$XDG_CONFIG_HOME/pmail`, else `~/.config/pmail`.
#[must_use]
pub fn config_dir() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("XDG_CONFIG_HOME")
        .or_else(|| var("HOME").map(|home| home.join(".config")))
        .map(|config| config.join("pmail"))
}

/// Where a client file of one's own goes: `google-client.json` in PMail's settings folder.
#[must_use]
pub fn client_path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("google-client.json"))
}

/// One sign-in's proof key: the verifier stays here, its challenge goes to Google's page.
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

impl Pkce {
    /// A fresh verifier, 32 random bytes in base64url.
    ///
    /// # Errors
    /// [`Error::SignIn`] when the system gives no randomness.
    pub fn new() -> Result<Self, Error> {
        let verifier = URL_SAFE_NO_PAD.encode(random::<32>()?);
        let challenge = challenge(&verifier);
        Ok(Self { verifier, challenge })
    }
}

fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| Error::SignIn("o sistema não deu números aleatórios".into()))?;
    Ok(bytes)
}

/// A random `state` that ties the redirect to this sign-in.
///
/// # Errors
/// [`Error::SignIn`] when the system gives no randomness.
pub fn state() -> Result<String, Error> {
    Ok(URL_SAFE_NO_PAD.encode(random::<16>()?))
}

/// The S256 challenge of a verifier: its SHA-256 in base64url.
#[must_use]
pub fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()))
}

/// Google's sign-in page for this app, the account `hint` already typed.
#[must_use]
pub fn authorize_url(app: &App, redirect: &str, challenge: &str, state: &str, hint: &str) -> String {
    let scope = SCOPES.join(" ");
    let query = [
        ("client_id", app.id.as_str()),
        ("redirect_uri", redirect),
        ("response_type", "code"),
        ("scope", &scope),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
        ("state", state),
        // A refresh token, and asked for again on every sign-in, so a second sign-in still gets one.
        ("access_type", "offline"),
        ("prompt", "consent"),
        ("login_hint", hint),
    ];
    format!("{AUTHORIZE}?{}", form(&query))
}

/// `key=value&…`, each side percent-encoded.
pub(crate) fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(key, value)| format!("{}={}", encode(key), encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Percent-encodes all but RFC 3986's unreserved characters.
pub(crate) fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Undoes percent-encoding; in a form (`plus` true) a `+` is also a space.
pub(crate) fn decode(text: &str, plus: bool) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' if plus => out.push(b' '),
            b'%' if i + 2 < bytes.len() => match std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            {
                Some(byte) => {
                    out.push(byte);
                    i += 2;
                }
                None => out.push(b'%'),
            },
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What the browser's request line says: the code when it is this sign-in's redirect, nothing for another request
/// (the favicon).
///
/// # Errors
/// [`Error::Denied`] when the person refused, [`Error::SignIn`] for another sign-in's redirect or Google's error.
pub fn redirect(line: &str, state: &str) -> Result<Option<String>, Error> {
    let target = line.split_whitespace().nth(1).unwrap_or_default();
    let Some(query) = target.strip_prefix("/?") else {
        return Ok(None);
    };
    let pairs: Vec<(String, String)> = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(key, value)| (decode(key, true), decode(value, true)))
        .collect();
    let get = |key: &str| pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    if get("state") != Some(state) {
        return Err(Error::SignIn("o navegador voltou de outro login".into()));
    }
    match (get("code"), get("error")) {
        (_, Some("access_denied")) => Err(Error::Denied),
        (_, Some(error)) => Err(Error::SignIn(error.to_owned())),
        (Some(code), None) => Ok(Some(code.to_owned())),
        (None, None) => Err(Error::SignIn("o Google não mandou o código".into())),
    }
}

/// What a sign-in leaves: the address it signed in as and its tokens.
#[derive(Debug, Clone)]
pub struct Tokens {
    pub email: String,
    pub access: String,
    pub refresh: String,
    /// How long the access token lasts.
    pub seconds: u64,
}

#[derive(Deserialize)]
struct Reply {
    access_token: Option<String>,
    expires_in: Option<u64>,
    refresh_token: Option<String>,
    scope: Option<String>,
    id_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

fn reply(text: &str) -> Result<Reply, Error> {
    let reply: Reply = serde_json::from_str(text).map_err(|e| Error::SignIn(format!("resposta do Google: {e}")))?;
    match reply.error.as_deref() {
        Some("invalid_grant") => Err(Error::Revoked),
        Some(error) => Err(Error::SignIn(
            reply.error_description.clone().unwrap_or_else(|| error.to_owned()),
        )),
        None => Ok(reply),
    }
}

/// The token endpoint's answer to a code: the tokens and, from the ID token's claims, the address.
///
/// The ID token came straight from Google's token endpoint over TLS, so its claims are read without checking its
/// signature, as `OpenID` Connect allows for that channel.
///
/// # Errors
/// [`Error::Scope`] when the person unticked Gmail or the calendar, [`Error::SignIn`] for an answer without them.
pub fn tokens(text: &str) -> Result<Tokens, Error> {
    let reply = reply(text)?;
    let granted = reply.scope.unwrap_or_default();
    let granted: Vec<&str> = granted.split_whitespace().collect();
    if !granted.contains(&MAIL) {
        return Err(Error::Scope("o acesso ao Gmail".into()));
    }
    if !granted.contains(&CALENDAR) {
        return Err(Error::Scope("o acesso à Google Agenda".into()));
    }
    let missing = |what: &str| Error::SignIn(format!("o Google não mandou {what}"));
    let id_token = reply.id_token.ok_or_else(|| missing("a identidade"))?;
    Ok(Tokens {
        email: email(&id_token).ok_or_else(|| missing("o endereço da conta"))?,
        access: reply.access_token.ok_or_else(|| missing("o token de acesso"))?,
        refresh: reply.refresh_token.ok_or_else(|| missing("o token de renovação"))?,
        seconds: reply.expires_in.unwrap_or(3600),
    })
}

/// The `email` claim of an ID token.
fn email(id_token: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Claims {
        email: String,
    }
    let payload = id_token.split('.').nth(1)?;
    let json = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    serde_json::from_slice::<Claims>(&json).ok().map(|c| c.email)
}

/// The token endpoint's answer to a refresh: the new access token and how long it lasts.
///
/// # Errors
/// [`Error::Revoked`] when the refresh token no longer works, [`Error::SignIn`] for another refusal.
pub fn refreshed(text: &str) -> Result<(String, u64), Error> {
    let reply = reply(text)?;
    let token = reply
        .access_token
        .ok_or_else(|| Error::SignIn("o Google não renovou o acesso".into()))?;
    Ok((token, reply.expires_in.unwrap_or(3600)))
}

/// The one-shot server the browser hands the code back to, on a free loopback port.
pub struct Loopback {
    listener: TcpListener,
    address: SocketAddr,
}

/// Stops a [`Loopback::wait`] from another thread: it knocks on the port with the cancel request.
pub struct Canceller {
    address: SocketAddr,
}

/// The request [`Canceller`] knocks with; no browser sends it.
const CANCEL: &str = "/pmail-cancel";

impl Canceller {
    pub fn cancel(&self) {
        // A wait that already ended has closed the port: nothing to stop.
        if let Ok(mut stream) = TcpStream::connect(self.address) {
            let _ = stream.write_all(format!("GET {CANCEL} HTTP/1.1\r\n\r\n").as_bytes());
        }
    }
}

impl Loopback {
    /// A server on a free port of 127.0.0.1.
    ///
    /// # Errors
    /// [`Error::SignIn`] when no port is free.
    pub fn bind() -> Result<Self, Error> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|e| Error::SignIn(format!("não abri a porta local do login: {e}")))?;
        let address = listener
            .local_addr()
            .map_err(|e| Error::SignIn(format!("não li a porta local do login: {e}")))?;
        Ok(Self { listener, address })
    }

    /// The `redirect_uri` Google sends the browser back to.
    #[must_use]
    pub fn redirect_uri(&self) -> String {
        format!("http://{}", self.address)
    }

    #[must_use]
    pub fn canceller(&self) -> Canceller {
        Canceller { address: self.address }
    }

    /// Answers the browser's requests until one is this sign-in's redirect, and gives its code.
    ///
    /// # Errors
    /// [`Error::Cancelled`] when a [`Canceller`] knocked, else as [`redirect`].
    pub fn wait(&self, state: &str) -> Result<String, Error> {
        loop {
            let (stream, _) = self
                .listener
                .accept()
                .map_err(|e| Error::SignIn(format!("a porta local do login fechou: {e}")))?;
            let Some(line) = request_line(&stream) else {
                continue;
            };
            if line.split_whitespace().nth(1) == Some(CANCEL) {
                return Err(Error::Cancelled);
            }
            let found = redirect(&line, state);
            let page = match &found {
                Ok(Some(_)) => Some(DONE_PAGE),
                Ok(None) => None,
                Err(_) => Some(REFUSED_PAGE),
            };
            answer(stream, page);
            if let Some(code) = found? {
                return Ok(code);
            }
        }
    }
}

/// How long a connection may stay silent: browsers open some ahead of use, and one that sends nothing would keep
/// the redirect and the cancel waiting behind it.
const IDLE: Duration = Duration::from_secs(2);

fn request_line(stream: &TcpStream) -> Option<String> {
    stream.set_read_timeout(Some(IDLE)).ok()?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    // The headers are read off so the browser's request is whole before the answer.
    let mut header = String::new();
    while reader.read_line(&mut header).is_ok_and(|n| n > 0) && header.trim_end() != "" {
        header.clear();
    }
    Some(line)
}

fn answer(mut stream: TcpStream, page: Option<&str>) {
    let reply = page.map_or_else(
        || "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
        |page| {
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
                page.len()
            )
        },
    );
    // The browser may have gone; the code it brought is what matters.
    let _ = stream.write_all(reply.as_bytes());
}
