//! The sign-in that hands PMail a Google account's tokens.

use crate::Error;
use crate::auth;
use crate::oauth::{self, App, Canceller, Loopback, Pkce, Tokens};

/// A sign-in under way: the browser is sent to [`SignIn::url`], and [`SignIn::finish`] waits for it to come back.
pub struct SignIn {
    app: App,
    pkce: Pkce,
    state: String,
    loopback: Loopback,
    pub url: String,
}

impl SignIn {
    /// Starts a sign-in for the address typed, `hint`.
    ///
    /// # Errors
    /// [`Error::NoClient`] when this build has no OAuth client, else when no local port is free.
    pub fn begin(hint: &str) -> Result<Self, Error> {
        let app = App::find()?;
        let pkce = Pkce::new()?;
        let state = oauth::state()?;
        let loopback = Loopback::bind()?;
        let url = oauth::authorize_url(&app, &loopback.redirect_uri(), &pkce.challenge, &state, hint);
        Ok(Self {
            app,
            pkce,
            state,
            loopback,
            url,
        })
    }

    /// What stops [`SignIn::finish`] from another thread.
    #[must_use]
    pub fn canceller(&self) -> Canceller {
        self.loopback.canceller()
    }

    /// Waits for the browser and trades its code for the account's address and tokens; keeping them is the caller's.
    ///
    /// # Errors
    /// [`Error::Cancelled`], [`Error::Denied`], a missing permission, or why the token endpoint refused.
    pub fn finish(self) -> Result<Tokens, Error> {
        let code = self.loopback.wait(&self.state)?;
        auth::exchange(&self.app, &code, &self.pkce.verifier, &self.loopback.redirect_uri())
    }
}
