//! The profile behind the window, as Thunderbird's profile folder: one `pmail.db` holding the accounts, their
//! passwords (sealed with the profile's key), the mail kept and the address books, and the engine syncing every
//! account in the background. Adding an account signs in first, as Thunderbird's account setup does; the settings
//! PMail kept in files before the profile existed move into it on the first run.

use std::sync::Arc;

use pmail_google::SignIn;
use pmail_google::auth::Auth as GoogleAuth;
use pmail_google::oauth::App;
use pmail_store::{Account, Endpoint, NewAccount, Security, Server, Store};

use crate::alerts::Alerts;
use crate::engine::{Engine, Status};
use crate::exchange::Exchange;
use crate::imap::ImapAccount;
use crate::prefs::{self, Prefs};
use crate::remote::Remote;
use crate::source::{Accounts, AddressBooks, Book, Contact, Failure, GoogleSignIn, Mailbox, StoredContact, say};
use crate::stored::Stored;

mod admin;
mod legacy;

/// The profile: the store and the engine over it.
pub struct Profile {
    engine: Arc<Engine>,
    /// Whether the system's login entry follows the settings: only for the profile in its folder.
    login_entry: bool,
    /// The organizations administered, reached once and kept while their settings stay.
    admins: admin::Reached,
}

impl Profile {
    /// The profile in its folder ([`pmail_store::profile`]), with the older files moved in and every account
    /// syncing.
    ///
    /// # Errors
    /// When there is no home folder or the database cannot be opened.
    pub fn open() -> Result<Self, Failure> {
        let folder = pmail_store::profile().ok_or("sem pasta pessoal para guardar o perfil")?;
        let store = Store::open(&folder).map_err(say)?;
        legacy::migrate(&store);
        Ok(Self {
            login_entry: true,
            ..Self::over(Arc::new(store))
        })
    }

    /// The profile over `store`, every account it keeps syncing.
    #[must_use]
    pub fn over(store: Arc<Store>) -> Self {
        let profile = Self {
            engine: Arc::new(Engine::new(store)),
            login_entry: false,
            admins: admin::Reached::default(),
        };
        profile.resume();
        profile
    }

    /// The store the engine syncs into.
    #[must_use]
    pub fn store(&self) -> &Store {
        self.engine.store()
    }

    /// The mail of every account, as the window reads it.
    #[must_use]
    pub fn mailbox(&self) -> Arc<dyn Mailbox> {
        Arc::new(Stored::new(self.engine.clone()))
    }

    /// The person's alerts for new mail.
    #[must_use]
    pub fn alerts(&self) -> Alerts {
        Alerts::new(self.engine.store().clone(), self.engine.clone())
    }

    /// Stops every account's sync, so another process can take the profile over (a restart into a new version).
    pub fn pause(&self) {
        for account in self.store().accounts().unwrap_or_default() {
            self.engine.stop(account.id);
        }
    }

    /// Writes or removes the system's login entry for the binary running now, as `enabled` says; nothing for a
    /// profile that is not in its folder.
    pub fn follow_login(&self, enabled: bool) {
        if self.login_entry
            && let Err(error) = crate::desktop::autostart::set(enabled)
        {
            eprintln!("pmail: starting at login did not change: {error}");
        }
    }

    /// Syncs every account, at the start and again after [`Profile::pause`].
    pub fn resume(&self) {
        for account in self.store().accounts().unwrap_or_default() {
            self.start(&account);
        }
    }

    /// Starts syncing an account; one whose server cannot be built says why in its status, shown by the sidebar and
    /// the settings, and its folders show the mail kept.
    fn start(&self, account: &Account) {
        match remote(self.store(), account) {
            Ok(remote) => self.engine.run(account.id, remote),
            Err(error) => self.engine.fail(account.id, error),
        }
    }
}

/// A password kept in the profile.
fn password(store: &Store, origin: &str, username: &str) -> Result<String, Failure> {
    store
        .password(origin, username)
        .map_err(say)?
        .ok_or_else(|| "A senha desta conta não está guardada: digite-a nas configurações da conta.".to_owned())
}

/// The sender line of an account: `Name <address>`, the name quoted when it needs to be, or the address alone.
#[must_use]
pub fn me(full_name: &str, email: &str) -> String {
    pmail_core::mail::line(full_name, email)
}

/// The server of an account kept, signing in with its kept password or token.
///
/// # Errors
/// When its password or token is not kept, or this build has no Google client.
pub fn remote(store: &Store, account: &Account) -> Result<Arc<dyn Remote>, Failure> {
    build(&account.server, &Sender::of(account), &Secrets::Kept(store))
}

/// Who an account sends as: what goes out with each message.
struct Sender<'a> {
    full_name: &'a str,
    email: &'a str,
    reply_to: &'a str,
    organization: &'a str,
}

impl<'a> Sender<'a> {
    fn of(account: &'a Account) -> Self {
        Self {
            full_name: &account.full_name,
            email: &account.email,
            reply_to: &account.reply_to,
            organization: &account.organization,
        }
    }
}

/// Where a server's secrets come from: the profile, or what was just typed.
enum Secrets<'a> {
    Kept(&'a Store),
    Typed(&'a str),
}

impl Secrets<'_> {
    fn get(&self, origin: &str, username: &str) -> Result<String, Failure> {
        match self {
            Self::Kept(store) => password(store, origin, username),
            Self::Typed(secret) => Ok((*secret).to_owned()),
        }
    }
}

fn build(server: &Server, sender: &Sender<'_>, secrets: &Secrets<'_>) -> Result<Arc<dyn Remote>, Failure> {
    let (full_name, email) = (sender.full_name, sender.email);
    // The server's logins in order, the incoming server's first.
    let mut logins = server.logins(email).into_iter();
    let mut secret = || -> Result<String, Failure> {
        let (origin, username) = logins.next().ok_or("a conta não tem login")?;
        secrets.get(&origin, &username)
    };
    Ok(match server {
        Server::Exchange { url, username } => {
            Arc::new(Exchange::new(url, username, &secret()?).reply_to(sender.reply_to))
        }
        Server::Google => {
            let auth = Arc::new(GoogleAuth::new(App::find().map_err(say)?, secret()?, None));
            Arc::new(
                ImapAccount::google(me(full_name, email), email, auth).identity(sender.reply_to, sender.organization),
            )
        }
        Server::Imap { incoming, outgoing } => {
            let side = |end: &Endpoint, secret: String| -> (pmail_imap::Server, pmail_imap::Auth) {
                (
                    pmail_imap::Server {
                        host: end.host.clone(),
                        port: end.port,
                        security: match end.security {
                            Security::Tls => pmail_imap::Security::Tls,
                            Security::StartTls => pmail_imap::Security::StartTls,
                            Security::Plain => pmail_imap::Security::Plain,
                        },
                    },
                    pmail_imap::Auth::Password {
                        user: end.username.clone(),
                        password: secret,
                    },
                )
            };
            let incoming = side(incoming, secret()?);
            let outgoing = side(outgoing, secret()?);
            Arc::new(
                ImapAccount::new(me(full_name, email), incoming, outgoing)
                    .identity(sender.reply_to, sender.organization),
            )
        }
    })
}

/// Keeps the password a server signs in with, under each login it uses. A Google token is kept by its sign-in,
/// never as a password typed.
fn keep_password(store: &Store, server: &Server, email: &str, secret: &str) -> Result<(), Failure> {
    if *server == Server::Google {
        return Ok(());
    }
    for (origin, username) in server.logins(email) {
        store.set_password(&origin, &username, secret).map_err(say)?;
    }
    Ok(())
}

/// Forgets the secrets an account's server signed in with (as it was: removed, or before its server changed), but
/// those an account still kept signs in with: identities of one mailbox, or IMAP accounts sharing an SMTP server.
fn forget(store: &Store, account: &Account) -> Result<(), Failure> {
    let used: Vec<(String, String)> = store
        .accounts()
        .map_err(say)?
        .iter()
        .flat_map(|a| a.server.logins(&a.email))
        .collect();
    for login in account.server.logins(&account.email) {
        if !used.contains(&login) {
            store.remove_login(&login.0, &login.1).map_err(say)?;
        }
    }
    Ok(())
}

/// Turns what the autodetection found into the account's server.
#[must_use]
pub fn server_of(found: &pmail_autoconfig::Found) -> Server {
    let end = |e: &pmail_autoconfig::Endpoint| Endpoint {
        host: e.host.clone(),
        port: e.port,
        security: match e.security {
            pmail_autoconfig::Security::Tls => Security::Tls,
            pmail_autoconfig::Security::StartTls => Security::StartTls,
            pmail_autoconfig::Security::Plain => Security::Plain,
        },
        username: e.username.clone(),
        oauth: e.oauth,
    };
    match found {
        pmail_autoconfig::Found::Exchange { ews_url, username, .. } => Server::Exchange {
            url: ews_url.clone(),
            username: username.clone(),
        },
        pmail_autoconfig::Found::Imap { incoming, outgoing, .. } => Server::Imap {
            incoming: end(incoming),
            outgoing: end(outgoing),
        },
        pmail_autoconfig::Found::Google => Server::Google,
    }
}

impl Accounts for Profile {
    fn list(&self) -> Vec<Account> {
        self.store().accounts().unwrap_or_default()
    }

    fn status(&self, id: i64) -> Status {
        self.engine.status(id)
    }

    fn detect(&self, email: &str, password: &str) -> Result<Vec<Server>, Failure> {
        let found = pmail_autoconfig::find(email, password).map_err(say)?;
        Ok(found.iter().map(server_of).collect())
    }

    fn add(&self, new: &NewAccount, password: &str) -> Result<i64, Failure> {
        if new.server == Server::Google {
            return Err("Uma conta Google entra pelo login no navegador.".into());
        }
        let sender = Sender {
            full_name: &new.full_name,
            email: &new.email,
            reply_to: "",
            organization: "",
        };
        let remote = build(&new.server, &sender, &Secrets::Typed(password))?;
        remote.check()?;
        let id = self.store().add_account(new).map_err(say)?;
        keep_password(self.store(), &new.server, &new.email, password)?;
        self.engine.run(id, remote);
        Ok(id)
    }

    fn update(&self, account: &Account, password: Option<&str>) -> Result<(), Failure> {
        let store = self.store();
        let before = store.account(account.id).map_err(say)?;
        let moved = before.server != account.server;
        let typed = password.filter(|p| !p.is_empty() && account.server != Server::Google);
        // A server that changed keeps the password it had, unless a new one was typed.
        let secret = typed
            .map(str::to_owned)
            .or_else(|| moved.then(|| first_secret(store, &before)).flatten());
        // What the server is built from: the rest (name, signature, options) is read from the store as needed.
        let rebuilt = moved
            || typed.is_some()
            || before.full_name != account.full_name
            || before.email != account.email
            || before.reply_to != account.reply_to
            || before.organization != account.organization;
        if !rebuilt {
            store.update_account(account).map_err(say)?;
            self.engine.wake(account.id);
            return Ok(());
        }
        let remote = match &secret {
            Some(secret) => build(&account.server, &Sender::of(account), &Secrets::Typed(secret))?,
            None => remote(store, account)?,
        };
        if moved || typed.is_some() {
            remote.check()?;
        }
        store.update_account(account).map_err(say)?;
        if moved {
            forget(store, &before)?;
        }
        if let Some(secret) = &secret {
            keep_password(store, &account.server, &account.email, secret)?;
        }
        // The sender's identity goes out with each message: its worker starts again with it.
        self.engine.run(account.id, remote);
        Ok(())
    }

    fn remove(&self, id: i64) -> Result<(), Failure> {
        let account = self.store().account(id).map_err(say)?;
        self.engine.stop(id);
        // Gone first, so only the accounts left keep its logins.
        self.store().remove_account(id).map_err(say)?;
        forget(self.store(), &account)
    }

    fn order(&self, ids: &[i64]) -> Result<(), Failure> {
        self.store().order_accounts(ids).map_err(say)
    }

    fn sync_now(&self, id: i64) {
        // Mail and the address book, in one wake.
        self.engine.sync_contacts(id);
    }

    fn google_begin(
        &self,
        name: &str,
        full_name: &str,
        address: &str,
        account: Option<i64>,
    ) -> Result<GoogleSignIn, Failure> {
        let sign_in = SignIn::begin(address).map_err(say)?;
        let url = sign_in.url.clone();
        let canceller = sign_in.canceller();
        let engine = self.engine.clone();
        let (name, full_name) = (name.trim().to_owned(), full_name.trim().to_owned());
        Ok(GoogleSignIn {
            url,
            // The wait blocks on the browser's answer; the window runs it off the UI thread.
            done: Box::pin(async move {
                let tokens = sign_in.finish().map_err(say)?;
                let store = engine.store();
                let existing = match account {
                    Some(id) => Some(store.account(id).map_err(say)?),
                    None => store
                        .accounts()
                        .map_err(say)?
                        .into_iter()
                        .find(|a| a.server == Server::Google && a.email.eq_ignore_ascii_case(&tokens.email)),
                };
                let (full, email) = existing
                    .as_ref()
                    .map_or((full_name.clone(), tokens.email.clone()), |a| {
                        (a.full_name.clone(), a.email.clone())
                    });
                if !email.eq_ignore_ascii_case(&tokens.email) {
                    return Err(format!("O login foi com {}, não com {email}.", tokens.email));
                }
                let auth = Arc::new(GoogleAuth::new(
                    App::find().map_err(say)?,
                    tokens.refresh.clone(),
                    Some((tokens.access, tokens.seconds)),
                ));
                let (reply_to, organization) = existing.as_ref().map_or((String::new(), String::new()), |a| {
                    (a.reply_to.clone(), a.organization.clone())
                });
                let remote: Arc<dyn Remote> =
                    Arc::new(ImapAccount::google(me(&full, &email), &email, auth).identity(&reply_to, &organization));
                remote.check()?;
                let id = match existing {
                    Some(a) => a.id,
                    None => store
                        .add_account(&NewAccount {
                            name: if name.is_empty() { email.clone() } else { name },
                            full_name: full,
                            email: email.clone(),
                            server: Server::Google,
                        })
                        .map_err(say)?,
                };
                store
                    .set_password(pmail_store::logins::GOOGLE_ORIGIN, &email, &tokens.refresh)
                    .map_err(say)?;
                engine.run(id, remote);
                Ok(id)
            }),
            cancel: Box::new(move || canceller.cancel()),
        })
    }

    fn prefs(&self) -> Prefs {
        Prefs::parse(self.store().pref(prefs::KEY).ok().flatten().as_deref())
    }

    fn save_prefs(&self, prefs: &Prefs) -> Result<(), Failure> {
        let at_login = self.prefs().desktop.start_at_login;
        self.store().set_pref(prefs::KEY, &prefs.render()).map_err(say)?;
        if prefs.desktop.start_at_login != at_login {
            self.follow_login(prefs.desktop.start_at_login);
        }
        Ok(())
    }

    fn agents(&self) -> Vec<crate::agents::Seen> {
        crate::agents::look()
    }

    fn set_agent(&self, agent: prefs::Agent, install: bool) -> Result<(), Failure> {
        crate::agents::set(agent, install)
    }

    fn activity(&self, limit: u32) -> crate::source::Activity {
        let midnight = chrono::Local::now()
            .date_naive()
            .and_time(chrono::NaiveTime::MIN)
            .and_local_timezone(chrono::Local)
            .earliest()
            .map_or(0, |at| at.timestamp());
        let totals = self.store().activity_totals(midnight).unwrap_or_else(|error| {
            eprintln!("pmail: the agents' activity did not read ({error})");
            Vec::new()
        });
        let last = self.store().activity(limit).unwrap_or_else(|error| {
            eprintln!("pmail: the agents' history did not read ({error})");
            Vec::new()
        });
        (totals, last)
    }
}

impl AddressBooks for Profile {
    fn books(&self) -> Result<Vec<Book>, Failure> {
        self.store().books().map_err(say)
    }

    fn contacts(&self, book: Option<i64>, filter: &str) -> Result<Vec<StoredContact>, Failure> {
        self.store().contacts(book, filter).map_err(say)
    }

    fn contact(&self, id: i64) -> Result<StoredContact, Failure> {
        self.store().contact(id).map_err(say)
    }

    fn save(&self, book: i64, id: Option<i64>, contact: &Contact) -> Result<i64, Failure> {
        let saved = self.store().save_contact(book, id, contact).map_err(say)?;
        self.push(book);
        Ok(saved)
    }

    fn delete(&self, id: i64) -> Result<(), Failure> {
        let book = self.store().contact(id).map_err(say)?.book_id;
        self.store().delete_contact(id).map_err(say)?;
        self.push(book);
        Ok(())
    }

    fn refresh(&self) {
        for account in self.store().accounts().unwrap_or_default() {
            self.engine.sync_contacts(account.id);
        }
    }

    fn version(&self) -> u64 {
        self.store().version()
    }
}

impl Profile {
    /// Sends a book's changes to its server now, when it has one.
    fn push(&self, book: i64) {
        if let Some(account) = self.store().book(book).ok().and_then(|b| b.account_id) {
            self.engine.sync_contacts(account);
        }
    }
}

/// The password an account's first server signs in with, from the profile; a Google token is no password.
fn first_secret(store: &Store, account: &Account) -> Option<String> {
    if account.server == Server::Google {
        return None;
    }
    let (origin, username) = account.server.logins(&account.email).into_iter().next()?;
    password(store, &origin, &username).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sender_carries_the_name() {
        assert_eq!(
            (me("Ana Lima", "ana@example.com"), me("Lima, Ana", "ana@example.com")),
            (
                "Ana Lima <ana@example.com>".to_owned(),
                "\"Lima, Ana\" <ana@example.com>".to_owned()
            )
        );
    }

    #[test]
    fn a_sender_without_a_name_is_the_address() {
        assert_eq!(me(" ", "ana@example.com"), "ana@example.com");
    }

    #[test]
    fn exchange_found_becomes_its_server() {
        let found = pmail_autoconfig::Found::Exchange {
            ews_url: "https://mail.example.com/EWS/Exchange.asmx".into(),
            username: "ana".into(),
            display_name: "Ana".into(),
            source: pmail_autoconfig::Source::Autodiscover,
        };

        assert_eq!(
            server_of(&found),
            Server::Exchange {
                url: "https://mail.example.com/EWS/Exchange.asmx".into(),
                username: "ana".into(),
            }
        );
    }

    fn exchange_account(store: &Store, email: &str, username: &str) -> i64 {
        store
            .add_account(&NewAccount {
                name: email.into(),
                full_name: String::new(),
                email: email.into(),
                server: Server::Exchange {
                    url: "https://mail.example.com/EWS/Exchange.asmx".into(),
                    username: username.into(),
                },
            })
            .unwrap()
    }

    const NO_PASSWORD: &str = "A senha desta conta não está guardada: digite-a nas configurações da conta.";

    #[test]
    fn an_account_that_cannot_open_says_why_in_its_status() {
        let store = Arc::new(Store::in_memory().unwrap());
        let id = exchange_account(&store, "ana@example.com", "ana");

        let profile = Profile::over(store);

        assert_eq!(
            (
                Accounts::status(&profile, id).error.as_deref(),
                profile.mailbox().problems()
            ),
            (
                Some(NO_PASSWORD),
                vec![("ana@example.com".to_owned(), NO_PASSWORD.to_owned())]
            )
        );
    }

    #[test]
    fn what_an_account_that_cannot_open_is_asked_answers_why() {
        let store = Arc::new(Store::in_memory().unwrap());
        let id = exchange_account(&store, "ana@example.com", "ana");
        let profile = Profile::over(store);

        let made = profile.mailbox().folder_new(Some(&format!("a{id}")), "Projetos");

        assert_eq!(made, Err(NO_PASSWORD.to_owned()));
    }

    #[test]
    fn removing_an_account_keeps_the_login_another_account_signs_in_with() {
        let store = Arc::new(Store::in_memory().unwrap());
        let profile = Profile::over(store.clone());
        // Two identities of the same mailbox: one sign-in.
        let ana = exchange_account(&store, "ana@example.com", "ana");
        exchange_account(&store, "vendas@example.com", "ana");
        store.set_password("ews://mail.example.com", "ana", "segredo").unwrap();

        profile.remove(ana).unwrap();

        assert_eq!(
            store.password("ews://mail.example.com", "ana").unwrap().as_deref(),
            Some("segredo")
        );
    }

    #[test]
    fn removing_the_last_account_on_a_login_forgets_it() {
        let store = Arc::new(Store::in_memory().unwrap());
        let profile = Profile::over(store.clone());
        let ana = exchange_account(&store, "ana@example.com", "ana");
        store.set_password("ews://mail.example.com", "ana", "segredo").unwrap();

        profile.remove(ana).unwrap();

        assert_eq!(store.password("ews://mail.example.com", "ana").unwrap(), None);
    }

    #[test]
    fn an_added_account_keeps_its_password_under_its_servers() {
        let store = Store::in_memory().unwrap();
        let server = Server::Imap {
            incoming: Endpoint {
                host: "imap.example.com".into(),
                port: 993,
                security: Security::Tls,
                username: "ana".into(),
                oauth: false,
            },
            outgoing: Endpoint {
                host: "smtp.example.com".into(),
                port: 465,
                security: Security::Tls,
                username: "ana".into(),
                oauth: false,
            },
        };

        keep_password(&store, &server, "ana@example.com", "segredo").unwrap();

        assert_eq!(
            password(&store, "smtp://smtp.example.com", "ana").as_deref(),
            Ok("segredo")
        );
    }
}
