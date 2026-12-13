//! SOAP over HTTPS with NTLM. NTLM authenticates a connection, not a request: the negotiate and authenticate legs
//! must ride one keep-alive HTTP/1.1 connection, which ureq's pool gives to sequential requests to one host. Each
//! post signs in afresh, so a connection the pool dropped costs one extra round trip, never a failure. Posts from
//! several threads (the app fetches a body while it marks the message read) take turns: interleaved, one post's
//! authenticate leg could ride the connection another negotiated, and the server refuses it as a wrong password.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use ntlmclient::{ChallengeMessage, Credentials, Flags, Message, NegotiateMessage};
use ureq::Agent;
use ureq::tls::{TlsConfig, TlsProvider};

use crate::Error;
use crate::config::Account;

/// What the server may answer, at most: an inbox page of text bodies stays far below it.
const LIMIT: u64 = 64 << 20;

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

    /// Posts one SOAP request and answers the reply's text.
    ///
    /// # Errors
    /// [`Error::Auth`] when the server refuses the credentials, [`Error::Http`] for the network or another status.
    pub fn post(&self, soap: &str) -> Result<String, Error> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let negotiate = Message::Negotiate(NegotiateMessage {
            flags: flags() | Flags::REQUEST_TARGET | Flags::NEGOTIATE_WORKSTATION_SUPPLIED,
            supplied_domain: String::new(),
            supplied_workstation: WORKSTATION.to_owned(),
            os_version: ntlmclient::OsVersion::default(),
        });
        let (status, challenge, _) = self.send(&negotiate, "")?;
        if status != 401 {
            return Err(Error::Http(format!("o servidor não pediu NTLM (HTTP {status})")));
        }
        let challenge = challenge.ok_or_else(|| Error::Http("o servidor não ofereceu NTLM".into()))?;
        let (status, _, body) = self.send(&self.authenticate(&challenge), soap)?;
        match status {
            200 => Ok(body),
            401 => Err(Error::Auth),
            // EWS answers a SOAP fault with 500; its text says why.
            500 if body.contains("Fault") => Ok(body),
            _ => Err(Error::Http(format!("HTTP {status}"))),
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
    fn send(&self, auth: &Message, soap: &str) -> Result<(u16, Option<ChallengeMessage>, String), Error> {
        let token = auth.to_bytes().map_err(|e| Error::Http(format!("NTLM: {e:?}")))?;
        let mut reply = self
            .agent
            .post(&self.account.url)
            .header("Authorization", format!("NTLM {}", BASE64_STANDARD.encode(token)))
            .header("Content-Type", "text/xml; charset=utf-8")
            .send(soap)
            .map_err(|e| Error::Http(e.to_string()))?;
        let challenge = reply
            .headers()
            .get_all("www-authenticate")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|v| v.strip_prefix("NTLM "))
            .and_then(|b64| BASE64_STANDARD.decode(b64.trim()).ok())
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
