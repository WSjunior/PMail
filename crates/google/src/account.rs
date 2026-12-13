//! The signed-in account as one value, and the sign-in that makes it.

use std::sync::Arc;

use chrono::{Local, Offset};

use crate::Error;
use crate::auth::{self, Auth};
use crate::calendar::Calendar;
use crate::gmail::Gmail;
use crate::oauth::{self, App, Canceller, Loopback, Pkce};
use crate::send::{self, Outgoing, Respond};
use crate::store::{self, Kept};

/// A Google account: its Gmail and its calendars, sharing one token.
pub struct Google {
    pub email: String,
    /// The person's name, the sender's name in what the account sends.
    pub name: String,
    pub gmail: Gmail,
    pub calendar: Calendar,
    auth: Arc<Auth>,
}

impl Google {
    fn open(app: App, kept: Kept, refresh: String, access: Option<(String, u64)>) -> Self {
        let auth = Arc::new(Auth::new(app, refresh, access));
        let Kept { email, name } = kept;
        Self {
            name,
            gmail: Gmail::new(email.clone(), auth.clone()),
            calendar: Calendar::new(auth.clone()),
            email,
            auth,
        }
    }

    /// The account kept on this computer, none when there is none.
    ///
    /// # Errors
    /// Why the kept account could not be read, or [`Error::NoClient`] when this build has no OAuth client.
    pub fn load() -> Result<Option<Self>, Error> {
        let Some((kept, refresh)) = store::load()? else {
            return Ok(None);
        };
        Ok(Some(Self::open(App::find()?, kept, refresh, None)))
    }

    /// Sends a message, answering the message with id `answers` when there is one.
    ///
    /// # Errors
    /// Why the original could not be read, an address did not parse or Gmail refused it.
    pub fn send(&self, outgoing: &Outgoing<'_>, answers: Option<(Respond, &str)>) -> Result<(), Error> {
        let original = answers
            .map(|(how, id)| self.gmail.raw(id).map(|raw| (how, raw)))
            .transpose()?;
        let here = Local::now().offset().fix();
        let me = if self.name.trim().is_empty() {
            self.email.clone()
        } else {
            format!("\"{}\" <{}>", self.name.trim().replace('"', ""), self.email)
        };
        let message = send::compose(
            &me,
            outgoing,
            original.as_ref().map(|(how, raw)| (*how, raw.as_slice())),
            here,
        )?;
        send::deliver(&self.email, &self.auth.token()?, &message)
    }
}

/// A sign-in under way: the browser is sent to [`SignIn::url`], and [`SignIn::finish`] waits for it to come back.
pub struct SignIn {
    app: App,
    name: String,
    pkce: Pkce,
    state: String,
    loopback: Loopback,
    pub url: String,
}

impl SignIn {
    /// Starts a sign-in for the address typed, `hint`, by the person named `name`.
    ///
    /// # Errors
    /// [`Error::NoClient`] when this build has no OAuth client, else when no local port is free.
    pub fn begin(hint: &str, name: &str) -> Result<Self, Error> {
        let app = App::find()?;
        let pkce = Pkce::new()?;
        let state = oauth::state()?;
        let loopback = Loopback::bind()?;
        let url = oauth::authorize_url(&app, &loopback.redirect_uri(), &pkce.challenge, &state, hint);
        Ok(Self {
            app,
            name: name.to_owned(),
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

    /// Waits for the browser, trades its code for the tokens, checks Gmail takes them and keeps the account.
    ///
    /// # Errors
    /// [`Error::Cancelled`], [`Error::Denied`], a missing permission, or why Gmail or the keyring refused.
    pub fn finish(self) -> Result<Google, Error> {
        let code = self.loopback.wait(&self.state)?;
        let tokens = auth::exchange(&self.app, &code, &self.pkce.verifier, &self.loopback.redirect_uri())?;
        let kept = Kept {
            email: tokens.email.clone(),
            name: self.name,
        };
        let google = Google::open(
            self.app,
            kept,
            tokens.refresh.clone(),
            Some((tokens.access, tokens.seconds)),
        );
        google.gmail.check()?;
        store::save(&google.email, &google.name, &tokens.refresh)?;
        Ok(google)
    }
}
