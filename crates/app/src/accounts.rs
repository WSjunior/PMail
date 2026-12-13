//! The accounts kept on this computer, opened together: the Exchange account in its file and the Google account in
//! the keyring, one mailbox when there is one, both merged when there are two, the sample when there is none.

use std::sync::Arc;

use chrono::NaiveDate;
use pmail_google::{Google, SignIn, store};

use crate::combined::Combined;
use crate::exchange::{self, Exchange};
use crate::google::GoogleMail;
use crate::source::{Accounts, Failure, GoogleSignIn, Mailbox, Sample, Server, ServerForm, say};

/// Every account kept, as the window reads them. An account that does not load is left out and says why on stderr:
/// the others still open.
#[must_use]
pub fn open(today: NaiveDate) -> Arc<dyn Mailbox> {
    let mut parts: Vec<Arc<dyn Mailbox>> = Vec::new();
    match Exchange::load() {
        Ok(exchange) => parts.push(Arc::new(exchange)),
        // No account file is the normal first run.
        Err(pmail_ews::Error::Unconfigured(_)) => {}
        Err(error) => eprintln!("pmail: a conta Exchange não carregou ({error})"),
    }
    match Google::load() {
        Ok(Some(google)) => parts.push(Arc::new(GoogleMail::new(google))),
        Ok(None) => {}
        Err(error) => eprintln!("pmail: a conta Google não carregou ({error})"),
    }
    match parts.len() {
        0 => Arc::new(Sample::new(today)),
        1 => parts.remove(0),
        _ => Arc::new(Combined::new(parts)),
    }
}

/// The account files behind the settings; every change opens the accounts again.
pub struct LocalAccounts {
    pub today: NaiveDate,
}

impl Accounts for LocalAccounts {
    fn shown(&self) -> Server {
        exchange::shown()
    }

    fn check(&self, form: &ServerForm) -> Result<(), Failure> {
        exchange::check(form)
    }

    fn save(&self, form: &ServerForm) -> Result<Arc<dyn Mailbox>, Failure> {
        exchange::save(form)?;
        Ok(open(self.today))
    }

    fn google(&self) -> Option<String> {
        store::kept().ok().flatten().map(|kept| kept.email)
    }

    fn google_begin(&self, name: &str, address: &str) -> Result<GoogleSignIn, Failure> {
        let sign_in = SignIn::begin(address, name).map_err(say)?;
        let url = sign_in.url.clone();
        let canceller = sign_in.canceller();
        let today = self.today;
        Ok(GoogleSignIn {
            url,
            // The wait blocks on the browser's answer; the window runs it off the UI thread.
            done: Box::pin(async move {
                sign_in.finish().map_err(say)?;
                Ok(open(today))
            }),
            cancel: Box::new(move || canceller.cancel()),
        })
    }

    fn google_disconnect(&self) -> Result<Arc<dyn Mailbox>, Failure> {
        if let Some(email) = self.google() {
            store::forget(&email).map_err(say)?;
        }
        Ok(open(self.today))
    }
}
