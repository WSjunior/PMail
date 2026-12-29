//! The window's calls to the service: the window's traits ([`Mailbox`], [`Accounts`], [`AddressBooks`],
//! [`Organizations`]) carried as JSON. [`Remote`] implements them by sending each call through a [`Carrier`], and
//! [`Served`] answers each with the service's own, so the screens never know which side they are on.
//!
//! A call is `{"method": "mailbox.list", "args": [...]}`; its reply is `=` and the answer as JSON, or `!` and why the
//! call was not understood. The two sides may be different releases for a while (the service updates itself under an
//! open window), so what crosses only grows: a method keeps its name and arguments, a new one is refused in words by
//! an older service, and a field added to a type that crosses is `#[serde(default)]`. What cannot follow that raises
//! [`PROTOCOL`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine as _;
use chrono::NaiveDateTime;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agents::Seen;
use crate::organization::{
    Access, AdminConfig, Certificate, ContactFields, DirectoryGroup, Domain, Group, GroupChange, MailContact,
    MailboxChange, Member, NewGroup, NewMailbox, Organization, Organizations, Recipient, Reset, Right, Unit, Usage,
    User, UserChange,
};
use crate::prefs::Agent;
use crate::source::{
    Account, AccountServer, Accounts, Act, Activity, AddressBooks, Book, Contact, ContactPhones, Draft, Event, Failure,
    Filter, Folder, FolderUse, GoogleSignIn, Identity, Listing, Mailbox, NewAccount, NewEvent, NewFilter, Place, Prefs,
    Repeat, SignedIn, Status, StoredContact,
};

/// The language the two sides speak. It rises only with a change an older window or service would misread; a window
/// and a service that disagree do not call each other.
pub const PROTOCOL: u32 = 1;

/// Why a call has no reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Down {
    #[error("O serviço do PMail não respondeu; tente de novo.")]
    Away,
    /// The service took the call and ended before answering: it may have been done.
    #[error("O PMail parou no meio do pedido; confira se ele foi feito antes de tentar de novo.")]
    Cut,
    #[error("O PMail foi atualizado; reinicie a janela para continuar.")]
    Versions,
}

/// Takes a call to the service and brings its reply back.
pub trait Carrier: Send + Sync + 'static {
    /// The reply to `call`; a `patient` one waits for a service that is restarting.
    ///
    /// # Errors
    /// [`Down`], when there is no reply.
    fn carry(&self, call: &str, patient: bool) -> Result<String, Down>;
}

/// A call as it crosses.
#[derive(Serialize)]
struct Call<'a, A> {
    method: &'a str,
    args: A,
}

/// A call as it arrives.
#[derive(Deserialize)]
struct Called {
    method: String,
    #[serde(default)]
    args: Value,
}

/// An answer, as its reply.
fn reply<T: Serialize>(answer: &T) -> Result<String, String> {
    serde_json::to_string(answer).map_err(|error| error.to_string())
}

fn read<T: DeserializeOwned>(args: Value) -> Result<T, String> {
    serde_json::from_value(args).map_err(|error| error.to_string())
}

/// The answer in `reply`, or why there is none.
fn answer<T: DeserializeOwned>(reply: &str) -> Result<T, Failure> {
    match reply.split_at_checked(1) {
        Some(("=", json)) => {
            serde_json::from_str(json).map_err(|error| format!("O PMail respondeu algo ilegível ({error})."))
        }
        Some(("!", why)) => Err(format!(
            "O PMail não entendeu o pedido ({why}); reinicie a janela para usar a mesma versão."
        )),
        _ => Err("O PMail respondeu algo ilegível.".into()),
    }
}

/// A file's bytes, in base64 as JSON has no bytes.
struct Bytes(Vec<u8>);

impl Serialize for Bytes {
    fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&base64::engine::general_purpose::STANDARD.encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for Bytes {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let text = String::deserialize(from)?;
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

/// The window's side: every trait the window calls, answered by the service at the other end of the carrier.
#[derive(Clone)]
pub struct Remote(Arc<Far>);

struct Far {
    carrier: Arc<dyn Carrier>,
    /// The last reply to each call that cannot fail, by the call: what the window goes on with while the service is
    /// away. An empty list instead would read as a profile with no account, and default settings would be saved over
    /// the person's.
    last: Mutex<HashMap<String, String>>,
}

impl Remote {
    #[must_use]
    pub fn new(carrier: Arc<dyn Carrier>) -> Self {
        Self(Arc::new(Far {
            carrier,
            last: Mutex::default(),
        }))
    }

    fn encode(method: &str, args: impl Serialize) -> Result<String, Failure> {
        serde_json::to_string(&Call { method, args }).map_err(|error| error.to_string())
    }

    /// A call that may fail: the service's failure, or why it did not answer.
    fn fails<T: DeserializeOwned>(&self, method: &str, args: impl Serialize) -> Result<T, Failure> {
        let call = Self::encode(method, args)?;
        let reply = self.0.carrier.carry(&call, true).map_err(|down| down.to_string())?;
        answer::<Result<T, Failure>>(&reply)?
    }

    /// A reading that cannot fail: with the service away, what it last answered, at once.
    fn kept<T: DeserializeOwned + Default>(&self, method: &str, args: impl Serialize) -> T {
        let Ok(call) = Self::encode(method, args) else {
            return T::default();
        };
        let known = self.last().get(&call).cloned();
        let read = match self.0.carrier.carry(&call, known.is_none()) {
            Ok(reply) => answer(&reply).map(|value| (value, reply)),
            Err(down) => Err(down.to_string()),
        };
        match read {
            Ok((value, reply)) => {
                self.last().insert(call, reply);
                value
            }
            Err(_) => known.and_then(|reply| answer(&reply).ok()).unwrap_or_default(),
        }
    }

    /// A call that cannot fail and whose answer is not worth keeping: nothing, with the service away.
    fn loose<T: DeserializeOwned + Default>(&self, method: &str, args: impl Serialize) -> T {
        Self::encode(method, args)
            .ok()
            .and_then(|call| self.0.carrier.carry(&call, false).ok())
            .and_then(|reply| answer(&reply).ok())
            .unwrap_or_default()
    }

    fn last(&self) -> MutexGuard<'_, HashMap<String, String>> {
        self.0.last.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One organization at the other end: its account goes ahead of each call's arguments.
struct RemoteOrganization {
    remote: Remote,
    account: i64,
    domain: String,
    me: String,
}

impl RemoteOrganization {
    fn fails<T: DeserializeOwned>(&self, method: &str, args: impl Serialize) -> Result<T, Failure> {
        self.remote.fails(method, (self.account, args))
    }
}

/// An argument that arrived, as the trait's method takes it.
trait Lend<'a, T> {
    fn lend(&'a self) -> T;
}

impl<'a, T> Lend<'a, &'a T> for T {
    fn lend(&'a self) -> &'a T {
        self
    }
}

impl<'a> Lend<'a, &'a str> for String {
    fn lend(&'a self) -> &'a str {
        self
    }
}

impl<'a, T> Lend<'a, &'a [T]> for Vec<T> {
    fn lend(&'a self) -> &'a [T] {
        self
    }
}

impl<'a> Lend<'a, Option<&'a str>> for Option<String> {
    fn lend(&'a self) -> Option<&'a str> {
        self.as_deref()
    }
}

impl<'a, T> Lend<'a, Option<&'a T>> for Option<T> {
    fn lend(&'a self) -> Option<&'a T> {
        self.as_ref()
    }
}

macro_rules! lend_copies {
    ($($copy:ty),*) => {
        $(impl Lend<'_, $copy> for $copy {
            fn lend(&self) -> $copy {
                *self
            }
        })*
    };
}

lend_copies!(i64, u32, bool, Option<i64>, NaiveDateTime, Right, Agent);

/// Both ends of a trait, from one list of its methods: the client's `impl`, and the function that answers a method by
/// its name (none for one not in the list). Each method says how it goes when the service is away ([`Remote::fails`],
/// [`Remote::kept`] or [`Remote::loose`]) and each argument the type it arrives as. What the braces hold goes into the
/// `impl` as it is.
macro_rules! both_ends {
    (
        $trait:ident for $remote:ty, $serve:ident, $prefix:literal;
        $($how:ident $name:ident($($arg:ident: $given:ty as $owned:ty),*) -> $ret:ty;)*
        {$($own:tt)*}
    ) => {
        impl $trait for $remote {
            $(fn $name(&self $(, $arg: $given)*) -> $ret {
                self.$how(concat!($prefix, ".", stringify!($name)), ($($arg,)*))
            })*
            $($own)*
        }

        fn $serve(target: &dyn $trait, method: &str, args: Value) -> Option<Result<String, String>> {
            Some(match method {
                $(stringify!($name) => read(args).and_then(|($($arg,)*): ($($owned,)*)| {
                    reply(&target.$name($(Lend::lend(&$arg)),*))
                }),)*
                _ => return None,
            })
        }
    };
}

both_ends! {
    Mailbox for Remote, serve_mailbox, "mailbox";
    kept accounts() -> Vec<String>;
    kept live() -> bool;
    fails folders() -> Result<Vec<Folder>, Failure>;
    fails list(place: &Place as Place, limit: u32 as u32) -> Result<Listing, Failure>;
    fails body(id: &str as String) -> Result<String, Failure>;
    fails act(act: &Act as Act, ids: &[String] as Vec<String>) -> Result<Vec<String>, Failure>;
    fails send(draft: &Draft as Draft) -> Result<(), Failure>;
    fails events(from: NaiveDateTime as NaiveDateTime, to: NaiveDateTime as NaiveDateTime)
        -> Result<Vec<Event>, Failure>;
    fails create_event(event: &NewEvent as NewEvent) -> Result<String, Failure>;
    fails delete_event(id: &str as String) -> Result<(), Failure>;
    fails folder_new(parent: Option<&str> as Option<String>, name: &str as String) -> Result<String, Failure>;
    fails folder_rename(id: &str as String, name: &str as String) -> Result<(), Failure>;
    fails folder_delete(id: &str as String) -> Result<(), Failure>;
    fails folder_uses(account: &str as String) -> Result<Vec<FolderUse>, Failure>;
    fails folder_remove_empty(id: &str as String) -> Result<(), Failure>;
    fails contact_phones(account: &str as String) -> Result<Vec<ContactPhones>, Failure>;
    fails clean_phones(id: &str as String) -> Result<Vec<Repeat>, Failure>;
    fails filters(account: &str as String) -> Result<Vec<Filter>, Failure>;
    fails filter_new(new: &NewFilter as NewFilter) -> Result<String, Failure>;
    fails filter_delete(id: &str as String, drop_outlook: bool as bool) -> Result<(), Failure>;
    fails message(id: &str as String) -> Result<pmail_core::Message, Failure>;
    kept version() -> u64;
    fails search(text: &str as String, limit: u32 as u32) -> Result<Option<Listing>, Failure>;
    kept identities() -> Vec<Identity>;
    loose complete(typed: &str as String) -> Vec<String>;
    loose refresh() -> ();
    kept problems() -> Vec<(String, String)>;
    {
        fn attachment(&self, id: &str) -> Result<Vec<u8>, Failure> {
            self.fails("mailbox.attachment", (id,)).map(|Bytes(file)| file)
        }
    }
}

both_ends! {
    Accounts for Remote, serve_accounts, "accounts";
    kept list() -> Vec<Account>;
    kept status(id: i64 as i64) -> Status;
    fails detect(email: &str as String, password: &str as String) -> Result<Vec<AccountServer>, Failure>;
    fails add(new: &NewAccount as NewAccount, password: &str as String) -> Result<i64, Failure>;
    fails update(account: &Account as Account, password: Option<&str> as Option<String>) -> Result<(), Failure>;
    fails remove(id: i64 as i64) -> Result<(), Failure>;
    fails order(ids: &[i64] as Vec<i64>) -> Result<(), Failure>;
    loose sync_now(id: i64 as i64) -> ();
    kept prefs() -> Prefs;
    fails save_prefs(prefs: &Prefs as Prefs) -> Result<(), Failure>;
    loose agents() -> Vec<Seen>;
    fails set_agent(agent: Agent as Agent, install: bool as bool) -> Result<(), Failure>;
    kept activity(limit: u32 as u32) -> Activity;
    {
        /// The sign-in runs in the service, which keeps it by a number until its end is asked for.
        fn google_begin(
            &self,
            name: &str,
            full_name: &str,
            address: &str,
            account: Option<i64>,
        ) -> Result<GoogleSignIn, Failure> {
            let (id, url): (u64, String) = self.fails("accounts.google_begin", (name, full_name, address, account))?;
            let (waiting, cancelling) = (self.clone(), self.clone());
            Ok(GoogleSignIn {
                url,
                done: Box::pin(async move { waiting.fails("accounts.google_done", (id,)) }),
                cancel: Box::new(move || cancelling.loose("accounts.google_cancel", (id,))),
            })
        }
    }
}

both_ends! {
    AddressBooks for Remote, serve_books, "books";
    fails books() -> Result<Vec<Book>, Failure>;
    fails contacts(book: Option<i64> as Option<i64>, filter: &str as String) -> Result<Vec<StoredContact>, Failure>;
    fails contact(id: i64 as i64) -> Result<StoredContact, Failure>;
    fails save(book: i64 as i64, id: Option<i64> as Option<i64>, contact: &Contact as Contact) -> Result<i64, Failure>;
    fails delete(id: i64 as i64) -> Result<(), Failure>;
    loose refresh() -> ();
    kept version() -> u64;
    {}
}

both_ends! {
    Organizations for Remote, serve_organizations, "organizations";
    kept administered() -> Vec<(i64, String)>;
    kept config(account: i64 as i64) -> Option<AdminConfig>;
    fails save_config(account: i64 as i64, config: Option<&AdminConfig> as Option<AdminConfig>)
        -> Result<(), Failure>;
    fails certificate(controller: &str as String) -> Result<Certificate, Failure>;
    fails detect(account: i64 as i64, controller: &str as String, pin: &str as String)
        -> Result<AdminConfig, Failure>;
    fails test(account: i64 as i64, config: &AdminConfig as AdminConfig) -> Result<(), Failure>;
    {
        fn organization(&self, account: i64) -> Result<Arc<dyn Organization>, Failure> {
            let (domain, me) = self.fails("organizations.organization", (account,))?;
            Ok(Arc::new(RemoteOrganization {
                remote: self.clone(),
                account,
                domain,
                me,
            }))
        }
    }
}

both_ends! {
    Organization for RemoteOrganization, serve_organization, "organization";
    fails groups() -> Result<Vec<Group>, Failure>;
    fails members(group: &str as String) -> Result<Vec<Member>, Failure>;
    fails create_group(new: &NewGroup as NewGroup) -> Result<Group, Failure>;
    fails update_group(current: &Group as Group, change: &GroupChange as GroupChange) -> Result<Group, Failure>;
    fails add_member(group: &str as String, member: &str as String) -> Result<(), Failure>;
    fails remove_member(group: &str as String, member: &str as String) -> Result<(), Failure>;
    fails delete_group(group: &str as String) -> Result<(), Failure>;
    fails mailboxes() -> Result<Vec<crate::organization::Mailbox>, Failure>;
    fails usage(id: &str as String) -> Result<Usage, Failure>;
    fails access(mailbox: &crate::organization::Mailbox as crate::organization::Mailbox) -> Result<Access, Failure>;
    fails set_access(mailbox: &str as String, user: &str as String, right: Right as Right, grant: bool as bool)
        -> Result<(), Failure>;
    fails update_mailbox(
        current: &crate::organization::Mailbox as crate::organization::Mailbox,
        change: &MailboxChange as MailboxChange
    ) -> Result<crate::organization::Mailbox, Failure>;
    fails create_mailbox(new: &NewMailbox as NewMailbox)
        -> Result<(crate::organization::Mailbox, Option<String>), Failure>;
    fails remove_mailbox(id: &str as String, delete_account: bool as bool) -> Result<(), Failure>;
    fails contacts() -> Result<Vec<MailContact>, Failure>;
    fails create_contact(fields: &ContactFields as ContactFields) -> Result<MailContact, Failure>;
    fails update_contact(current: &MailContact as MailContact, fields: &ContactFields as ContactFields)
        -> Result<MailContact, Failure>;
    fails delete_contact(id: &str as String) -> Result<(), Failure>;
    fails recipients(query: &str as String) -> Result<Vec<Recipient>, Failure>;
    fails domains() -> Result<Vec<Domain>, Failure>;
    fails databases() -> Result<Vec<String>, Failure>;
    fails units() -> Result<Vec<Unit>, Failure>;
    fails users(query: &str as String) -> Result<Vec<User>, Failure>;
    fails user(dn: &str as String) -> Result<User, Failure>;
    fails update_user(current: &User as User, change: &UserChange as UserChange) -> Result<User, Failure>;
    fails reset_password(dn: &str as String, reset: &Reset as Reset) -> Result<String, Failure>;
    fails unlock(dn: &str as String) -> Result<(), Failure>;
    fails set_enabled(dn: &str as String, enabled: bool as bool) -> Result<(), Failure>;
    fails directory_groups(query: &str as String) -> Result<Vec<DirectoryGroup>, Failure>;
    fails membership(user: &str as String, group: &str as String, join: bool as bool) -> Result<(), Failure>;
    {
        fn domain(&self) -> String {
            self.domain.clone()
        }

        fn me(&self) -> String {
            self.me.clone()
        }
    }
}

/// A Google sign-in a window started: its end, until a call waits for it, and what stops it.
type SignIn = (Option<SignedIn>, Arc<dyn Fn() + Send + Sync>);

/// The service's side: what answers each call.
pub struct Served {
    pub mailbox: Arc<dyn Mailbox>,
    pub accounts: Arc<dyn Accounts>,
    pub books: Arc<dyn AddressBooks>,
    pub organizations: Arc<dyn Organizations>,
    sign_ins: Mutex<(u64, HashMap<u64, SignIn>)>,
}

impl Served {
    #[must_use]
    pub fn new(
        mailbox: Arc<dyn Mailbox>,
        accounts: Arc<dyn Accounts>,
        books: Arc<dyn AddressBooks>,
        organizations: Arc<dyn Organizations>,
    ) -> Self {
        Self {
            mailbox,
            accounts,
            books,
            organizations,
            sign_ins: Mutex::default(),
        }
    }

    /// Does what `call` asks; its reply.
    #[must_use]
    pub fn answer(&self, call: &str) -> String {
        let done = serde_json::from_str(call)
            .map_err(|error| error.to_string())
            .and_then(|Called { method, args }| self.run(&method, args));
        match done {
            Ok(json) => format!("={json}"),
            Err(why) => format!("!{why}"),
        }
    }

    fn run(&self, method: &str, args: Value) -> Result<String, String> {
        let (target, name) = method.split_once('.').unwrap_or((method, ""));
        let done = match (target, name) {
            ("mailbox", "attachment") => {
                let (id,): (String,) = read(args)?;
                Some(reply(&self.mailbox.attachment(&id).map(Bytes)))
            }
            ("mailbox", _) => serve_mailbox(&*self.mailbox, name, args),
            ("accounts", "google_begin") => Some(reply(&self.google_begin(&read(args)?))),
            ("accounts", "google_done") => {
                let (id,): (u64,) = read(args)?;
                Some(reply(&self.google_done(id)))
            }
            ("accounts", "google_cancel") => {
                let (id,): (u64,) = read(args)?;
                self.google_cancel(id);
                Some(reply(&()))
            }
            ("accounts", _) => serve_accounts(&*self.accounts, name, args),
            ("books", _) => serve_books(&*self.books, name, args),
            ("organizations", "organization") => {
                let (account,): (i64,) = read(args)?;
                let named = self.organizations.organization(account).map(|o| (o.domain(), o.me()));
                Some(reply(&named))
            }
            ("organizations", _) => serve_organizations(&*self.organizations, name, args),
            ("organization", _) => {
                let (account, args): (i64, Value) = read(args)?;
                match self.organizations.organization(account) {
                    Ok(organization) => serve_organization(&*organization, name, args),
                    Err(failure) => Some(reply(&Err::<(), Failure>(failure))),
                }
            }
            _ => None,
        };
        done.unwrap_or_else(|| Err(format!("{method} não existe nesta versão")))
    }

    fn sign_ins(&self) -> MutexGuard<'_, (u64, HashMap<u64, SignIn>)> {
        self.sign_ins.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn google_begin(
        &self,
        (name, full_name, address, account): &(String, String, String, Option<i64>),
    ) -> Result<(u64, String), Failure> {
        let begun = self.accounts.google_begin(name, full_name, address, *account)?;
        let mut kept = self.sign_ins();
        kept.0 += 1;
        let id = kept.0;
        kept.1.insert(id, (Some(begun.done), Arc::from(begun.cancel)));
        Ok((id, begun.url))
    }

    /// Waits for a sign-in's end, for as long as the person takes in the browser.
    fn google_done(&self, id: u64) -> Result<i64, Failure> {
        let done = self.sign_ins().1.get_mut(&id).and_then(|(done, _)| done.take());
        let ended = done.map_or_else(
            || Err("Este login com o Google não está mais em andamento.".to_owned()),
            futures::executor::block_on,
        );
        self.sign_ins().1.remove(&id);
        ended
    }

    fn google_cancel(&self, id: u64) {
        let cancel = self.sign_ins().1.get(&id).map(|(_, cancel)| cancel.clone());
        if let Some(cancel) = cancel {
            cancel();
        }
    }

    /// Stops the sign-ins under way: the window that waited for them is gone.
    pub fn cancel_sign_ins(&self) {
        let (unwaited, waited): (Vec<SignIn>, Vec<SignIn>) = {
            let mut kept = self.sign_ins();
            std::mem::take(&mut kept.1)
                .into_values()
                .partition(|(done, _)| done.is_some())
        };
        // One nobody waits for ends with its port; a waited one ends its wait.
        drop(unwaited);
        for (_, cancel) in waited {
            cancel();
        }
    }
}

/// Answers the calls in this same process: what the UI tests drive the window over, so that everything a screen
/// shows and changes crosses as it does between the two processes.
pub struct Loopback(pub Served);

impl Carrier for Loopback {
    fn carry(&self, call: &str, _patient: bool) -> Result<String, Down> {
        Ok(self.0.answer(call))
    }
}
