//! The account's access tokens: one is kept until shortly before it expires, then a new one is bought with the
//! refresh token the sign-in left.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use ureq::Agent;

use crate::Error;
use crate::oauth::{self, App, Tokens};

/// How long before its expiry a token is replaced, so a slow command never carries a stale one.
const MARGIN: Duration = Duration::from_secs(300);

struct Cached {
    token: String,
    until: Instant,
}

/// Hands out a valid access token, refreshing it when it is about to expire. Calls take turns, so one refresh
/// serves them all.
pub struct Auth {
    app: App,
    agent: Agent,
    refresh: String,
    cached: Mutex<Option<Cached>>,
}

impl Auth {
    /// The account's tokens; `access` is the one a sign-in just bought, with how long it lasts.
    #[must_use]
    pub fn new(app: App, refresh: String, access: Option<(String, u64)>) -> Self {
        let cached = access.map(|(token, seconds)| Cached {
            token,
            until: Instant::now() + Duration::from_secs(seconds),
        });
        Self {
            app,
            agent: crate::http::agent(),
            refresh,
            cached: Mutex::new(cached),
        }
    }

    /// A token that lasts at least a few more minutes.
    ///
    /// # Errors
    /// [`Error::Revoked`] when the person took the access back, else why the token endpoint could not be reached.
    pub fn token(&self) -> Result<String, Error> {
        let mut cached = self.cached.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(c) = cached.as_ref().filter(|c| c.until > Instant::now() + MARGIN) {
            return Ok(c.token.clone());
        }
        let (_, body) = crate::http::post_form(&self.agent, oauth::TOKEN, &refresh_form(&self.app, &self.refresh))?;
        let (token, seconds) = oauth::refreshed(&body)?;
        *cached = Some(Cached {
            token: token.clone(),
            until: Instant::now() + Duration::from_secs(seconds),
        });
        Ok(token)
    }
}

/// The token request that trades a refresh token for an access token.
#[must_use]
pub fn refresh_form(app: &App, refresh: &str) -> String {
    oauth::form(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh),
        ("client_id", &app.id),
        ("client_secret", &app.secret),
    ])
}

/// The token request that trades a sign-in's code, with its PKCE verifier, for the tokens.
#[must_use]
pub fn code_form(app: &App, code: &str, verifier: &str, redirect: &str) -> String {
    oauth::form(&[
        ("grant_type", "authorization_code"),
        ("code", code),
        ("code_verifier", verifier),
        ("redirect_uri", redirect),
        ("client_id", &app.id),
        ("client_secret", &app.secret),
    ])
}

/// Trades a sign-in's code for the account's address and tokens.
///
/// # Errors
/// [`Error::SignIn`] or [`Error::Scope`] when Google refused or a permission was left unticked, else the network.
pub fn exchange(app: &App, code: &str, verifier: &str, redirect: &str) -> Result<Tokens, Error> {
    let (_, body) = crate::http::post_form(
        &crate::http::agent(),
        oauth::TOKEN,
        &code_form(app, code, verifier, redirect),
    )?;
    oauth::tokens(&body)
}
