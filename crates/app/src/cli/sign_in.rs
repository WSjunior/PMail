//! `pmail entrar`: a Google account's sign-in from the terminal. The command answers Google's page at once and the
//! service waits for the browser, so whoever ran it can hand the address to the person.

use std::sync::{Arc, Mutex, PoisonError};

use super::{Reply, text};
use crate::source::{AccountServer, Accounts, Failure};

/// The last sign-in a command started.
#[derive(Default)]
pub struct SignIn(Mutex<Option<Started>>);

struct Started {
    address: String,
    /// None while the browser has not come back.
    ended: Arc<Mutex<Option<Result<i64, Failure>>>>,
    cancel: Box<dyn Fn() + Send + Sync>,
}

impl SignIn {
    /// Runs `pmail entrar` with what follows it: an account's name or address starts its sign-in, nothing tells how
    /// the last one went.
    pub fn run(&self, args: &[String], accounts: &dyn Accounts) -> Reply {
        let answer = if args.is_empty() {
            self.last()
        } else {
            self.begin(&args.join(" "), accounts)
        };
        answer.unwrap_or_else(|why| Reply {
            ok: false,
            ..text(&format!("erro: {why}"))
        })
    }

    fn last(&self) -> Result<Reply, Failure> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let started = kept.as_ref().ok_or("nenhum login começou; use pmail entrar <conta>")?;
        let ended = started.ended.lock().unwrap_or_else(PoisonError::into_inner);
        match &*ended {
            None => Ok(text(&format!("esperando o navegador entrar em {}", started.address))),
            Some(Ok(_)) => Ok(text(&format!("login feito: {}", started.address))),
            Some(Err(why)) => Err(why.clone()),
        }
    }

    fn begin(&self, wanted: &str, accounts: &dyn Accounts) -> Result<Reply, Failure> {
        let account = accounts
            .list()
            .into_iter()
            .find(|a| a.name.eq_ignore_ascii_case(wanted) || a.email.eq_ignore_ascii_case(wanted))
            .ok_or_else(|| format!("conta não encontrada: {wanted}. Veja pmail contas."))?;
        if account.server != AccountServer::Google {
            return Err(format!("{} não entra pelo Google", account.name));
        }
        let begun = accounts.google_begin(&account.name, &account.full_name, &account.email, Some(account.id))?;
        let ended = Arc::new(Mutex::new(None));
        let (keep, done) = (ended.clone(), begun.done);
        std::thread::Builder::new()
            .name("pmail-sign-in".into())
            .spawn(move || {
                let end = futures::executor::block_on(done);
                *keep.lock().unwrap_or_else(PoisonError::into_inner) = Some(end);
            })
            .map_err(|error| error.to_string())?;
        let started = Started {
            address: account.email,
            ended,
            cancel: begun.cancel,
        };
        let before = self.0.lock().unwrap_or_else(PoisonError::into_inner).replace(started);
        // Only the last page answered still signs in: an older one would hold its port for good.
        if let Some(before) = before {
            (before.cancel)();
        }
        Ok(text(&format!(
            "Abra no navegador desta máquina e permita tudo; depois, pmail entrar diz se deu certo:\n{}",
            begun.url
        )))
    }
}
