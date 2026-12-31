//! SOAP over HTTPS with NTLM. NTLM authenticates a connection, not a request: the negotiate and authenticate legs
//! must ride one keep-alive HTTP/1.1 connection, which ureq's pool gives to sequential requests to one host. Each
//! post signs in afresh, so a connection the pool dropped costs one extra round trip, never a failure. Posts from
//! several threads (the app fetches a body while it marks the message read) take turns: interleaved, one post's
//! authenticate leg could ride the connection another negotiated, and the server refuses it as a wrong password.
//! A server that throttles (`ErrorServerBusy`) is asked again after the wait it names, as Thunderbird does.

use std::io::Read;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use ntlmclient::{ChallengeMessage, Credentials, Flags, Message, NegotiateMessage};
use ureq::http::Response;
use ureq::tls::{TlsConfig, TlsProvider};
use ureq::{Agent, Body};

use crate::config::Account;
use crate::watch::Envelopes;
use crate::{Error, soap};

/// What the server may answer, at most: an inbox page of text bodies stays far below it.
const LIMIT: u64 = 64 << 20;

/// What a SOAP request is sent as.
const SOAP_TYPE: &str = "text/xml; charset=utf-8";

/// The workstation name the NTLM messages carry.
const WORKSTATION: &str = "PMAIL";

/// An EWS endpoint and the account that signs in to it.
pub struct Session {
    agent: Agent,
    account: Account,
    /// Held for a whole post, both legs, so no other post uses its connection between them.
    turn: Mutex<()>,
}

impl Session {
    #[must_use]
    pub fn new(account: Account) -> Self {
        let agent = Agent::config_builder()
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
            .into();
        Self {
            agent,
            account,
            turn: Mutex::new(()),
        }
    }

    /// Posts one SOAP request and answers the reply's text. A server that is busy and names how long to back off is
    /// asked again after that wait, as [`retry_busy`] does.
    ///
    /// # Errors
    /// [`Error::Auth`] when the server refuses the credentials, [`Error::Http`] for the network or another status.
    pub fn post(&self, soap: &str) -> Result<String, Error> {
        retry_busy(|| self.post_once(soap), &std::thread::sleep)
    }

    fn post_once(&self, soap: &str) -> Result<String, Error> {
        match self.sign_in(&self.account.url, soap, SOAP_TYPE, true)? {
            Reply::Unchallenged(401, _) => Err(Error::Http("o servidor não ofereceu NTLM".into())),
            Reply::Unchallenged(status, _) => Err(Error::Http(format!("o servidor não pediu NTLM (HTTP {status})"))),
            Reply::Signed(200, body) => Ok(body),
            Reply::Signed(401, _) => Err(Error::Auth),
            // EWS answers a SOAP fault with 500; its text says why.
            Reply::Signed(500, body) if body.contains("Fault") => Ok(body),
            Reply::Signed(status, _) => Err(Error::Http(format!("HTTP {status}"))),
        }
    }

    /// Posts `body` to any URL of the server with the same sign-in, such as an Autodiscover POX request, and
    /// answers the status and the reply's text whatever the status: a redirect is not followed, and a server that
    /// asks for no sign-in answers the first reply.
    ///
    /// # Errors
    /// [`Error::Auth`] when the server still refuses after the NTLM exchange, [`Error::Http`] for the network.
    pub fn post_to(&self, url: &str, body: &str, content_type: &str) -> Result<(u16, String), Error> {
        match self.sign_in(url, body, content_type, false)? {
            Reply::Signed(401, _) => Err(Error::Auth),
            Reply::Unchallenged(status, body) | Reply::Signed(status, body) => Ok((status, body)),
        }
    }

    /// Posts one SOAP request whose reply the server keeps open, and gives `each` every envelope as it arrives, until
    /// it answers false, the reply ends or `limit` passes. It holds the session's turn all along: other posts need
    /// a session of their own.
    ///
    /// # Errors
    /// As [`Session::post`]; a reply cut short, or still open at `limit`, is [`Error::Http`].
    pub fn stream(&self, soap: &str, limit: Duration, each: &mut dyn FnMut(&str) -> bool) -> Result<(), Error> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let leg = Leg {
            url: &self.account.url,
            content_type: SOAP_TYPE,
            follow: true,
            limit: Some(limit),
        };
        let (status, challenge, _) = self.send(&leg, &negotiate(), "")?;
        let Some(challenge) = challenge.filter(|_| status == 401) else {
            return Err(Error::Http(format!("o servidor não pediu NTLM (HTTP {status})")));
        };
        let mut reply = self.reply(&leg, &self.authenticate(&challenge), soap)?;
        match reply.status().as_u16() {
            200 | 500 => {}
            401 => return Err(Error::Auth),
            status => return Err(Error::Http(format!("HTTP {status}"))),
        }
        let mut reader = reply.body_mut().as_reader();
        let mut envelopes = Envelopes::default();
        let mut piece = [0; 8192];
        loop {
            let read = reader.read(&mut piece).map_err(|e| Error::Http(e.to_string()))?;
            if read == 0 {
                return Ok(());
            }
            for envelope in envelopes.push(&piece[..read]) {
                if !each(&envelope) {
                    return Ok(());
                }
            }
        }
    }

    /// Both NTLM legs on one connection. The negotiate leg goes whatever scheme the server offers: an Autodiscover
    /// endpoint that advertises only `Negotiate` still takes an NTLM token.
    fn sign_in(&self, url: &str, body: &str, content_type: &str, follow: bool) -> Result<Reply, Error> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let leg = Leg {
            url,
            content_type,
            follow,
            limit: None,
        };
        let (status, challenge, reply) = self.send(&leg, &negotiate(), "")?;
        match challenge {
            Some(challenge) if status == 401 => {
                let (status, _, reply) = self.send(&leg, &self.authenticate(&challenge), body)?;
                Ok(Reply::Signed(status, reply))
            }
            _ => Ok(Reply::Unchallenged(status, reply)),
        }
    }

    fn authenticate(&self, challenge: &ChallengeMessage) -> Message {
        let info: Vec<u8> = challenge
            .target_information
            .iter()
            .flat_map(ntlmclient::TargetInfoEntry::to_bytes)
            .collect();
        let credentials = Credentials {
            username: self.account.username.clone(),
            password: self.account.password.clone(),
            domain: self.account.domain.clone(),
        };
        let response = ntlmclient::respond_challenge_ntlm_v2(
            challenge.challenge,
            &info,
            ntlmclient::get_ntlm_time(),
            &credentials,
        );
        response.to_message(&credentials, WORKSTATION, flags())
    }

    /// One leg: the status, the NTLM challenge the server sent, if any, and the body.
    fn send(&self, leg: &Leg, auth: &Message, body: &str) -> Result<(u16, Option<ChallengeMessage>, String), Error> {
        let mut reply = self.reply(leg, auth, body)?;
        let offers = reply.headers().get_all("www-authenticate");
        let challenge = challenge_token(offers.iter().filter_map(|v| v.to_str().ok()))
            .and_then(|b64| BASE64_STANDARD.decode(b64).ok())
            .and_then(|bytes| match Message::try_from(bytes.as_slice()) {
                Ok(Message::Challenge(c)) => Some(c),
                _ => None,
            });
        let body = reply
            .body_mut()
            .with_config()
            .limit(LIMIT)
            .read_to_string()
            .map_err(|e| Error::Http(e.to_string()))?;
        Ok((reply.status().as_u16(), challenge, body))
    }

    /// One leg's reply, its body still to be read.
    fn reply(&self, leg: &Leg, auth: &Message, body: &str) -> Result<Response<Body>, Error> {
        let token = auth.to_bytes().map_err(|e| Error::Http(format!("NTLM: {e:?}")))?;
        let request = self
            .agent
            .post(leg.url)
            .header("Authorization", format!("NTLM {}", BASE64_STANDARD.encode(token)))
            .header("Content-Type", leg.content_type);
        let request = if leg.follow {
            request
        } else {
            request.config().max_redirects(0).build()
        };
        let request = match leg.limit {
            // Compressed, an event could wait in the server's or the decoder's buffer for the next one.
            Some(limit) => request
                .header("Accept-Encoding", "identity")
                .config()
                .timeout_global(Some(limit))
                .build(),
            None => request,
        };
        request.send(body).map_err(|e| Error::Http(e.to_string()))
    }
}

/// What a sign-in got: the negotiate leg's reply when the server sent no challenge, else the authenticate leg's.
enum Reply {
    Unchallenged(u16, String),
    Signed(u16, String),
}

/// Where a leg goes and how.
struct Leg<'a> {
    url: &'a str,
    content_type: &'a str,
    /// Whether a redirect is followed.
    follow: bool,
    /// How long the leg may take, when not the session's own limit.
    limit: Option<Duration>,
}

/// The first leg's message.
fn negotiate() -> Message {
    Message::Negotiate(NegotiateMessage {
        flags: flags() | Flags::REQUEST_TARGET | Flags::NEGOTIATE_WORKSTATION_SUPPLIED,
        supplied_domain: String::new(),
        supplied_workstation: WORKSTATION.to_owned(),
        os_version: ntlmclient::OsVersion::default(),
    })
}

/// The posts the app makes: anything that can send SOAP and answer the reply's text. [`Session`] is the real one;
/// a closure stands in for the server in tests.
pub trait Transport: Send + Sync {
    /// Posts one SOAP request and answers the reply's text.
    ///
    /// # Errors
    /// Why the request did not get a reply.
    fn post(&self, soap: &str) -> Result<String, Error>;

    /// Posts one SOAP request whose reply stays open, `each` taking every envelope as [`Session::stream`] says.
    /// Unless the transport really streams, the whole reply is cut once it ends.
    ///
    /// # Errors
    /// Why the request did not get a reply.
    fn stream(&self, soap: &str, limit: Duration, each: &mut dyn FnMut(&str) -> bool) -> Result<(), Error> {
        let _ = limit;
        let reply = self.post(soap)?;
        let _ = Envelopes::default().push(reply.as_bytes()).iter().all(|e| each(e));
        Ok(())
    }
}

impl Transport for Session {
    fn post(&self, soap: &str) -> Result<String, Error> {
        Self::post(self, soap)
    }

    fn stream(&self, soap: &str, limit: Duration, each: &mut dyn FnMut(&str) -> bool) -> Result<(), Error> {
        Self::stream(self, soap, limit, each)
    }
}

impl<F> Transport for F
where
    F: Fn(&str) -> Result<String, Error> + Send + Sync,
{
    fn post(&self, soap: &str) -> Result<String, Error> {
        self(soap)
    }
}

/// The NTLM challenge in a reply's `WWW-Authenticate` values, under the `NTLM` prefix or the `Negotiate` one, as
/// base64.
pub fn challenge_token<'a>(offers: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    offers
        .into_iter()
        .filter_map(|v| v.strip_prefix("NTLM ").or_else(|| v.strip_prefix("Negotiate ")))
        .map(str::trim)
        .find(|token| !token.is_empty())
}

/// How many times a request goes again while the server says it is busy.
pub const RETRIES: usize = 3;

/// Sends with `send` and, while the reply says the server is busy for a while ([`soap::back_off`]), waits that
/// long with `wait` and sends again, at most [`RETRIES`] times; the last reply is answered as it came, so a server
/// still busy reads as its refusal. A failure to send is not retried.
///
/// # Errors
/// What `send` failed with.
pub fn retry_busy(mut send: impl FnMut() -> Result<String, Error>, wait: &dyn Fn(Duration)) -> Result<String, Error> {
    let mut reply = send()?;
    for _ in 0..RETRIES {
        let Some(pause) = soap::back_off(&reply) else {
            break;
        };
        wait(pause);
        reply = send()?;
    }
    Ok(reply)
}

fn flags() -> Flags {
    Flags::NEGOTIATE_UNICODE | Flags::NEGOTIATE_NTLM
}

/// rustls's *ring* provider, deprecated for lacking post-quantum key exchange. The other one, aws-lc-rs, needs
/// cmake and a C toolchain at build, which keeps the Windows cross-build simple without; an on-premises Exchange
/// offers no post-quantum group either way.
#[expect(deprecated, reason = "the only provider that builds without a C toolchain")]
fn ring() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}
