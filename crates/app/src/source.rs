//! Where the window's mail and calendar come from: a [`Mailbox`] the window calls off the UI thread.
//!
//! Two answer it: [`Sample`], an in-memory mailbox for trying the app (`--sample`) and for the UI tests, and the
//! profile's mail ([`crate::stored::Stored`]), which the window reaches in the service through
//! [`crate::wire::Remote`]. Every call blocks; the window runs it on the background executor.

use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone as _};
use pmail_core::{Message, Section, Sender};
use serde::{Deserialize, Serialize};

pub use pmail_core::{Contact, ContactPhones, Filter, FolderUse, NewFilter, Phone, Repeat, Terms};
pub use pmail_store::{Account, Book, BookKind, NewAccount, Server as AccountServer, StoredContact};

pub use crate::engine::Status;
pub use crate::prefs::Prefs;
use crate::remote::ONLY_EXCHANGE;
use crate::sample;

/// A place the sidebar opens.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Place {
    Inbox,
    Vip,
    Flagged,
    Sent,
    Archive,
    Trash,
    /// The inbox's messages that arrived in one account, by its name.
    Account(String),
    /// One of the account's own folders, by its id.
    Folder(String),
    Calendar,
    Contacts,
    /// The Administração screen: an Exchange organization and its directory.
    Admin,
}

impl Place {
    /// Whether a message of the inbox this place lists shows in it: the VIPs and flagged messages are the inbox's.
    #[must_use]
    pub fn shows(&self, message: &Message) -> bool {
        match self {
            Self::Vip => message.vip,
            Self::Flagged => message.flagged,
            _ => true,
        }
    }
}

/// One of the account's own folders, in the sidebar's order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folder {
    pub id: String,
    pub name: String,
    /// 0 for a top folder.
    pub depth: u32,
    pub unread: u32,
    pub total: u32,
    /// The folder's job (inbox, sent…), which picks its icon.
    pub role: Option<pmail_core::sync::Role>,
    /// An account's heading: its folders follow it, one level deeper.
    pub account: bool,
}

/// A place's messages, newest first, and whether older ones are left.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Listing {
    pub messages: Vec<Message>,
    pub more: bool,
}

/// What a toolbar button or a shortcut does to messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Act {
    Read,
    Unread,
    Flag,
    Unflag,
    Archive,
    /// To Deleted Items.
    Trash,
    /// Gone at once, without Deleted Items: Thunderbird's "Remover imediatamente".
    Delete,
    /// Back to the inbox, from the archive or the trash.
    ToInbox,
    /// Back to Sent: what undoes moving a sent message.
    ToSent,
    /// Into one of the account's folders.
    Move(String),
}

/// How a draft answers the message it was written from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Respond {
    Reply,
    ReplyAll,
    Forward,
}

/// A message to send.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    /// The account it goes from, by an [`Identity::id`]; empty for the first, or for the account of the message it
    /// answers.
    pub from: String,
    /// Comma-separated addresses, as typed.
    pub to: String,
    pub cc: String,
    pub subject: String,
    /// Plain text; the sender turns it into HTML.
    pub body: String,
    pub answers: Option<(String, Respond)>,
}

impl Draft {
    /// The draft that answers or forwards `m`. A real account's server puts the original below what is typed; the
    /// sample writes it in.
    #[must_use]
    pub fn answering(m: &Message, respond: Respond, live: bool) -> Self {
        let strip = |subject: &str, prefixes: &[&str]| {
            let mut s = subject.trim();
            while let Some(rest) = prefixes.iter().find_map(|p| s.strip_prefix(p)) {
                s = rest.trim_start();
            }
            s.to_owned()
        };
        match respond {
            Respond::Reply | Respond::ReplyAll => Draft {
                to: if m.reply_to.is_empty() {
                    m.from.address.clone()
                } else {
                    m.reply_to.clone()
                },
                subject: format!("Re: {}", strip(&m.subject, &["Re:", "RE:", "re:"])),
                answers: Some((m.id.clone(), respond)),
                ..Draft::default()
            },
            Respond::Forward => Draft {
                subject: format!("Enc: {}", strip(&m.subject, &["Enc:", "ENC:", "Fwd:", "FW:", "Fw:"])),
                body: if live {
                    String::new()
                } else {
                    format!(
                        "\n\n---------- Mensagem encaminhada ----------\nDe: {} <{}>\nAssunto: {}\n\n{}",
                        m.from.name, m.from.address, m.subject, m.body
                    )
                },
                answers: Some((m.id.clone(), respond)),
                ..Draft::default()
            },
        }
    }
}

/// One calendar event, in the person's local time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    pub title: String,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub location: String,
    pub all_day: bool,
}

/// An event to create; the calendar gives it its id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewEvent {
    pub title: String,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub location: String,
    pub all_day: bool,
    pub notes: String,
}

/// What went wrong, in words the window can show.
pub type Failure = String;

/// An account's error, in the words its crate gives it.
pub fn say(error: impl std::fmt::Display) -> Failure {
    error.to_string()
}

/// A time the window gives, on this computer's clock; the earlier one when the clock goes back.
///
/// # Errors
/// When the time is skipped by the clock going forward.
pub fn local_time(at: NaiveDateTime) -> Result<DateTime<Local>, Failure> {
    Local
        .from_local_datetime(&at)
        .earliest()
        .ok_or_else(|| format!("{at} não existe no fuso local"))
}

/// The mail and calendar the window shows and changes.
///
/// Every call that can fail answers a [`Failure`], the words the window shows as they are.
#[expect(clippy::missing_errors_doc, reason = "the trait's doc says how every call fails")]
pub trait Mailbox: Send + Sync + 'static {
    /// The account's name for the sidebar's Contas, or the sample's accounts.
    fn accounts(&self) -> Vec<String>;
    /// Whether this is a real account: the sample gives no folders and says so.
    fn live(&self) -> bool;
    fn folders(&self) -> Result<Vec<Folder>, Failure>;
    fn list(&self, place: &Place, limit: u32) -> Result<Listing, Failure>;
    /// The message's body as HTML.
    fn body(&self, id: &str) -> Result<String, Failure>;
    /// The file of the attachment with this [`Attachment::id`](pmail_core::Attachment::id).
    fn attachment(&self, id: &str) -> Result<Vec<u8>, Failure>;
    /// Does `act` to the messages; the ids they have afterwards, in the same order (a server may give a moved
    /// message a new one), an empty one for a message deleted for good.
    fn act(&self, act: &Act, ids: &[String]) -> Result<Vec<String>, Failure>;
    fn send(&self, draft: &Draft) -> Result<(), Failure>;
    /// The events that overlap `[from, to)`.
    fn events(&self, from: NaiveDateTime, to: NaiveDateTime) -> Result<Vec<Event>, Failure>;
    /// The new event's id.
    fn create_event(&self, event: &NewEvent) -> Result<String, Failure>;
    fn delete_event(&self, id: &str) -> Result<(), Failure>;
    /// A new folder under `parent` (none: a top folder); its id.
    fn folder_new(&self, parent: Option<&str>, name: &str) -> Result<String, Failure>;
    fn folder_rename(&self, id: &str, name: &str) -> Result<(), Failure>;
    /// Deletes the folder with what it holds.
    fn folder_delete(&self, id: &str) -> Result<(), Failure>;
    /// What the server of the account named `account` says each of its mail folders holds now, by [`Folder::id`].
    fn folder_uses(&self, account: &str) -> Result<Vec<FolderUse>, Failure> {
        let _ = account;
        Err(ONLY_EXCHANGE.into())
    }
    /// Moves the folder to the trash if its server, asked now, says it may go ([`FolderUse::kept`]).
    fn folder_remove_empty(&self, id: &str) -> Result<(), Failure> {
        let _ = id;
        Err(ONLY_EXCHANGE.into())
    }
    /// The phone numbers of the contacts on the server of the account named `account`, with the repeated ones.
    fn contact_phones(&self, account: &str) -> Result<Vec<ContactPhones>, Failure> {
        let _ = account;
        Err(ONLY_EXCHANGE.into())
    }
    /// Takes the repeated numbers out of one contact, by the id [`Mailbox::contact_phones`] gives; what went.
    fn clean_phones(&self, id: &str) -> Result<Vec<Repeat>, Failure> {
        let _ = id;
        Err(ONLY_EXCHANGE.into())
    }
    /// The filters the server of the account named `account` runs on new mail, each folder by its [`Folder::id`]
    /// (or the server's name for it, when it is not one of the account's folders).
    fn filters(&self, account: &str) -> Result<Vec<Filter>, Failure>;
    /// Creates a filter on the server of the account the new filter's folder is in; its id.
    fn filter_new(&self, new: &NewFilter) -> Result<String, Failure>;
    fn filter_delete(&self, id: &str, drop_outlook: bool) -> Result<(), Failure>;
    /// Moves whenever what the window shows changed underneath it (a sync brought mail, a body was kept): the
    /// window lists again when it does. A mailbox that never changes on its own stays at 0.
    /// One message by its id, wherever it is kept.
    fn message(&self, id: &str) -> Result<Message, Failure> {
        let mut places = vec![Place::Inbox, Place::Sent, Place::Archive, Place::Trash];
        places.extend(
            self.folders()?
                .into_iter()
                .filter(|f| !f.account)
                .map(|f| Place::Folder(f.id)),
        );
        for place in places {
            if let Some(found) = self.list(&place, u32::MAX)?.messages.into_iter().find(|m| m.id == id) {
                return Ok(found);
            }
        }
        Err("Mensagem não encontrada".into())
    }

    fn version(&self) -> u64 {
        0
    }
    /// Every message that matches what was typed, across the whole mailbox; none when the mailbox has no index and
    /// the window filters the list it has.
    fn search(&self, text: &str, limit: u32) -> Result<Option<Listing>, Failure> {
        let _ = (text, limit);
        Ok(None)
    }
    /// The accounts a new message can go from, in the sidebar's order.
    fn identities(&self) -> Vec<Identity> {
        Vec::new()
    }
    /// Addresses for a recipient being typed, as `Name <address>` lines, best first.
    fn complete(&self, typed: &str) -> Vec<String> {
        let _ = typed;
        Vec::new()
    }
    /// Checks every account for new mail now.
    fn refresh(&self) {}
    /// Accounts whose last sync failed, with why.
    fn problems(&self) -> Vec<(String, String)> {
        Vec::new()
    }
}

/// An account a message can go from, as the compose window offers it, with Thunderbird's signature settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Identity {
    /// What [`Draft::from`] takes.
    pub id: String,
    /// The account's name, as [`Message::account`] carries it.
    pub account: String,
    /// `Name <address>`, or the address alone.
    pub line: String,
    pub signature: String,
    pub sign_replies: bool,
    pub sign_forwards: bool,
}

/// The address books kept in the profile, behind the Contatos view: the personal book and the collected addresses,
/// and each account's server book (Google's over `CardDAV`, Exchange's read-only). A change is kept at once and
/// sent to the server by the account's next sync, which [`AddressBooks::save`] and [`AddressBooks::delete`] start.
#[expect(
    clippy::missing_errors_doc,
    reason = "every call answers the refusal in the window's words"
)]
pub trait AddressBooks: Send + Sync + 'static {
    /// Every book: the personal one, the collected addresses, then the accounts'.
    fn books(&self) -> Result<Vec<Book>, Failure>;
    /// The contacts of one book (none: of every book) whose name, nickname or address holds `filter`, by name.
    fn contacts(&self, book: Option<i64>, filter: &str) -> Result<Vec<StoredContact>, Failure>;
    fn contact(&self, id: i64) -> Result<StoredContact, Failure>;
    /// Keeps a new (`id` none) or changed contact in `book`; its id.
    fn save(&self, book: i64, id: Option<i64>, contact: &Contact) -> Result<i64, Failure>;
    fn delete(&self, id: i64) -> Result<(), Failure>;
    /// Syncs every account's book now.
    fn refresh(&self);
    /// Counts the changes kept, so a view reads again when it grows.
    fn version(&self) -> u64;
}

/// What a Google sign-in ends with: the account's id.
pub type SignedIn = Pin<Box<dyn Future<Output = Result<i64, Failure>> + Send>>;

/// A Google sign-in waiting for the browser.
pub struct GoogleSignIn {
    /// Google's sign-in page, for the browser.
    pub url: String,
    /// Ends when the browser comes back, with the account added or signed in again.
    pub done: SignedIn,
    /// Stops the wait: `done` then ends with the cancellation.
    pub cancel: Box<dyn Fn() + Send + Sync>,
}

/// The accounts and settings kept in the profile, behind the settings screen. As Thunderbird's account setup, an
/// account is added only after its server took the sign-in, and a Google account through Google's sign-in in the
/// browser.
#[expect(
    clippy::missing_errors_doc,
    reason = "every call answers the refusal in the window's words"
)]
pub trait Accounts: Send + Sync + 'static {
    /// Every account, in the sidebar's order.
    fn list(&self) -> Vec<Account>;
    /// Whether the account is syncing, and why its last sync failed.
    fn status(&self, id: i64) -> Status;
    /// The servers an address and password could use, best first, as Thunderbird's account setup finds them. Blocks
    /// for a while: the window runs it off the UI thread.
    fn detect(&self, email: &str, password: &str) -> Result<Vec<AccountServer>, Failure>;
    /// Signs in to the new account's server, then keeps the account and its password; its id.
    fn add(&self, new: &NewAccount, password: &str) -> Result<i64, Failure>;
    /// Keeps an account's changed settings; a changed server or a new password signs in first.
    fn update(&self, account: &Account, password: Option<&str>) -> Result<(), Failure>;
    /// Removes the account, its mail kept and its password.
    fn remove(&self, id: i64) -> Result<(), Failure>;
    /// Puts the accounts in this order.
    fn order(&self, ids: &[i64]) -> Result<(), Failure>;
    /// Syncs the account and its address book now.
    fn sync_now(&self, id: i64);
    /// Starts signing in to Google as `address`: a new account named `name` for the person `full_name`, or the
    /// account `account` again.
    fn google_begin(
        &self,
        name: &str,
        full_name: &str,
        address: &str,
        account: Option<i64>,
    ) -> Result<GoogleSignIn, Failure>;
    /// The app's settings.
    fn prefs(&self) -> Prefs;
    fn save_prefs(&self, prefs: &Prefs) -> Result<(), Failure>;
    /// The coding agents on this machine and PMail's plugin in each. Runs their commands: off the UI thread.
    fn agents(&self) -> Vec<crate::agents::Seen>;
    /// Installs PMail's plugin in `agent`, or removes it. Blocks while the agent works: off the UI thread.
    fn set_agent(&self, agent: crate::prefs::Agent, install: bool) -> Result<(), Failure>;
    /// What agents did through the `pmail` commands: today's totals by kind, and the last `limit` commands, newest
    /// first.
    fn activity(&self, limit: u32) -> Activity;
}

/// What agents did through the `pmail` commands: today's totals by kind, and their last commands, newest first.
pub type Activity = (Vec<(String, u64)>, Vec<pmail_store::Activity>);

/// The sample mailbox: the fixed inbox, mail moved and sent while the app runs, and a week of events around `today`.
pub struct Sample {
    state: Mutex<SampleState>,
    identities: Mutex<Vec<Identity>>,
}

/// The sample's accounts, in the sidebar's order; folders made while the app runs go in [`SAMPLE_OWN`].
const SAMPLE_ACCOUNTS: [&str; 3] = ["Pessoal", "Trabalho", "Projetos"];
const SAMPLE_OWN: usize = 1;

struct SampleState {
    inbox: Vec<Message>,
    sent: Vec<Message>,
    archive: Vec<Message>,
    trash: Vec<Message>,
    /// Folders made while the app runs, and what was moved into each.
    folders: Vec<Folder>,
    filed: Vec<(String, Message)>,
    filters: Vec<Filter>,
    phones: Vec<ContactPhones>,
    events: Vec<Event>,
    next_id: u32,
}

impl Sample {
    #[must_use]
    pub fn new(today: NaiveDate) -> Self {
        Self {
            state: Mutex::new(SampleState {
                inbox: sample::inbox(),
                sent: Vec::new(),
                archive: Vec::new(),
                trash: Vec::new(),
                folders: Vec::new(),
                filed: Vec::new(),
                filters: Vec::new(),
                phones: Vec::new(),
                events: sample_events(today),
                next_id: 1,
            }),
            identities: Mutex::new(Vec::new()),
        }
    }

    /// The accounts a message can go from; none by default, so the compose sheet shows no "De".
    pub fn set_identities(&self, identities: Vec<Identity>) {
        *self
            .identities
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = identities;
    }

    /// The contacts [`Mailbox::contact_phones`] answers; none by default.
    pub fn set_phones(&self, phones: Vec<ContactPhones>) {
        self.state().phones = phones;
    }

    fn state(&self) -> std::sync::MutexGuard<'_, SampleState> {
        // A panic while holding the lock leaves plain data behind, still usable.
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Mailbox for Sample {
    fn accounts(&self) -> Vec<String> {
        SAMPLE_ACCOUNTS.iter().map(|&a| a.to_owned()).collect()
    }

    fn live(&self) -> bool {
        false
    }

    fn folders(&self) -> Result<Vec<Folder>, Failure> {
        let state = self.state();
        let mut out = Vec::new();
        for (at, name) in SAMPLE_ACCOUNTS.iter().enumerate() {
            let unread = state.inbox.iter().filter(|m| m.unread && m.account == *name).count();
            let total = state.inbox.iter().filter(|m| m.account == *name).count();
            out.push(Folder {
                id: format!("a{}", at + 1),
                name: (*name).to_owned(),
                unread: u32::try_from(unread).unwrap_or(u32::MAX),
                total: u32::try_from(total).unwrap_or(u32::MAX),
                account: true,
                ..Folder::default()
            });
            if at == SAMPLE_OWN {
                out.extend(state.folders.iter().map(|f| Folder {
                    depth: f.depth + 1,
                    total: u32::try_from(state.filed.iter().filter(|(id, _)| *id == f.id).count()).unwrap_or(u32::MAX),
                    ..f.clone()
                }));
            }
        }
        Ok(out)
    }

    fn identities(&self) -> Vec<Identity> {
        self.identities
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// The inbox's senders whose name or address holds what was typed.
    fn complete(&self, typed: &str) -> Vec<String> {
        let typed = typed.to_lowercase();
        let mut lines: Vec<String> = Vec::new();
        for m in &self.state().inbox {
            let hit = m.from.name.to_lowercase().contains(&typed) || m.from.address.to_lowercase().contains(&typed);
            let line = pmail_core::mail::line(&m.from.name, &m.from.address);
            if hit && !lines.contains(&line) {
                lines.push(line);
            }
        }
        lines.truncate(8);
        lines
    }

    fn list(&self, place: &Place, _limit: u32) -> Result<Listing, Failure> {
        let state = self.state();
        let inbox = state.inbox.iter();
        let messages = match place {
            Place::Inbox => inbox.cloned().collect(),
            Place::Vip => inbox.filter(|m| m.vip).cloned().collect(),
            Place::Flagged => inbox.filter(|m| m.flagged).cloned().collect(),
            Place::Account(name) => inbox.filter(|m| &m.account == name).cloned().collect(),
            Place::Sent => state.sent.clone(),
            Place::Archive => state.archive.clone(),
            Place::Trash => state.trash.clone(),
            Place::Folder(id) => state
                .filed
                .iter()
                .filter(|(f, _)| f == id)
                .map(|(_, m)| m.clone())
                .collect(),
            Place::Calendar | Place::Contacts | Place::Admin => Vec::new(),
        };
        Ok(Listing { messages, more: false })
    }

    fn body(&self, id: &str) -> Result<String, Failure> {
        let state = self.state();
        [&state.inbox, &state.sent, &state.archive, &state.trash]
            .into_iter()
            .flatten()
            .chain(state.filed.iter().map(|(_, m)| m))
            .find(|m| m.id == id)
            .map(|m| crate::body::from_text(&m.body))
            .ok_or_else(|| "Mensagem não encontrada".to_owned())
    }

    /// A line of text standing in for the file: the sample's attachments have no content.
    fn attachment(&self, id: &str) -> Result<Vec<u8>, Failure> {
        Ok(format!("Anexo de exemplo: {id}").into_bytes())
    }

    fn act(&self, act: &Act, ids: &[String]) -> Result<Vec<String>, Failure> {
        let mut state = self.state();
        let state = &mut *state;
        match act {
            Act::Read | Act::Unread | Act::Flag | Act::Unflag => {
                for m in [&mut state.inbox, &mut state.sent, &mut state.archive, &mut state.trash]
                    .into_iter()
                    .flatten()
                    .chain(state.filed.iter_mut().map(|(_, m)| m))
                    .filter(|m| ids.contains(&m.id))
                {
                    match act {
                        Act::Read => m.unread = false,
                        Act::Unread => m.unread = true,
                        Act::Flag => m.flagged = true,
                        _ => m.flagged = false,
                    }
                }
                Ok(ids.to_vec())
            }
            Act::Archive | Act::Trash | Act::ToInbox | Act::ToSent | Act::Delete | Act::Move(_) => {
                if let Act::Move(folder) = act
                    && !state.folders.iter().any(|f| &f.id == folder)
                {
                    return Err("Pasta não encontrada".into());
                }
                let moving = state.take(ids);
                let to = match act {
                    Act::Archive => &mut state.archive,
                    Act::Trash => &mut state.trash,
                    Act::ToInbox => &mut state.inbox,
                    Act::ToSent => &mut state.sent,
                    Act::Move(folder) => {
                        state.filed.extend(moving.into_iter().map(|m| (folder.clone(), m)));
                        return Ok(ids.to_vec());
                    }
                    // Deleted for good: nowhere, so no id.
                    _ => return Ok(vec![String::new(); ids.len()]),
                };
                to.splice(0..0, moving);
                Ok(ids.to_vec())
            }
        }
    }

    fn send(&self, draft: &Draft) -> Result<(), Failure> {
        let to = draft
            .to
            .split(',')
            .map(str::trim)
            .find(|a| !a.is_empty())
            .ok_or("A mensagem não tem destinatário")?;
        let account = self
            .identities
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .find(|i| i.id == draft.from)
            .map_or_else(|| "Pessoal".to_owned(), |i| i.account.clone());
        let mut state = self.state();
        let id = format!("sent-{}", state.next_id);
        state.next_id += 1;
        let preview = draft
            .body
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or_default()
            .to_owned();
        state.sent.insert(
            0,
            Message {
                id,
                // The Sent folder lists whom each message went to.
                from: Sender {
                    name: to.to_owned(),
                    address: to.to_owned(),
                },
                account,
                subject: draft.subject.clone(),
                preview,
                body: draft.body.clone(),
                time: "Agora".into(),
                date: "Agora".into(),
                received: 0,
                section: Section::Today,
                category: pmail_core::Category::Primary,
                group: None,
                unread: false,
                vip: false,
                flagged: false,
                summary: None,
                replies: Vec::new(),
                reply_to: String::new(),
                attachment: None,
            },
        );
        Ok(())
    }

    fn events(&self, from: NaiveDateTime, to: NaiveDateTime) -> Result<Vec<Event>, Failure> {
        let mut events: Vec<Event> = self
            .state()
            .events
            .iter()
            .filter(|e| e.start < to && e.end > from)
            .cloned()
            .collect();
        events.sort_by_key(|e| e.start);
        Ok(events)
    }

    fn create_event(&self, event: &NewEvent) -> Result<String, Failure> {
        if event.end < event.start {
            return Err("O término vem antes do início".into());
        }
        let mut state = self.state();
        let id = format!("event-{}", state.next_id);
        state.next_id += 1;
        state.events.push(Event {
            id: id.clone(),
            title: event.title.clone(),
            start: event.start,
            end: event.end,
            location: event.location.clone(),
            all_day: event.all_day,
        });
        Ok(id)
    }

    fn delete_event(&self, id: &str) -> Result<(), Failure> {
        let mut state = self.state();
        let before = state.events.len();
        state.events.retain(|e| e.id != id);
        if state.events.len() == before {
            Err("Evento não encontrado".into())
        } else {
            Ok(())
        }
    }

    fn folder_new(&self, parent: Option<&str>, name: &str) -> Result<String, Failure> {
        let name = name.trim();
        if name.is_empty() {
            return Err("A pasta precisa de um nome".into());
        }
        let mut state = self.state();
        let id = format!("folder-{}", state.next_id);
        state.next_id += 1;
        // An account's row stands for its top level.
        let parent = parent.filter(|p| !is_account_row(p));
        // A subfolder goes after its parent's last descendant, so the list keeps the tree's order.
        let (at, depth) = match parent {
            Some(parent) => {
                let i = state
                    .folders
                    .iter()
                    .position(|f| f.id == parent)
                    .ok_or("Pasta não encontrada")?;
                let depth = state.folders[i].depth;
                let end = state.folders[i + 1..].iter().take_while(|f| f.depth > depth).count();
                (i + 1 + end, depth + 1)
            }
            None => (state.folders.len(), 0),
        };
        state.folders.insert(
            at,
            Folder {
                id: id.clone(),
                name: name.to_owned(),
                depth,
                ..Folder::default()
            },
        );
        Ok(id)
    }

    fn folder_rename(&self, id: &str, name: &str) -> Result<(), Failure> {
        let name = name.trim();
        if name.is_empty() {
            return Err("A pasta precisa de um nome".into());
        }
        let mut state = self.state();
        let folder = state
            .folders
            .iter_mut()
            .find(|f| f.id == id)
            .ok_or("Pasta não encontrada")?;
        name.clone_into(&mut folder.name);
        Ok(())
    }

    fn folder_delete(&self, id: &str) -> Result<(), Failure> {
        let mut state = self.state();
        let i = state
            .folders
            .iter()
            .position(|f| f.id == id)
            .ok_or("Pasta não encontrada")?;
        let depth = state.folders[i].depth;
        let end = i + 1 + state.folders[i + 1..].iter().take_while(|f| f.depth > depth).count();
        let gone: Vec<String> = state.folders.drain(i..end).map(|f| f.id).collect();
        state.filed.retain(|(f, _)| !gone.contains(f));
        Ok(())
    }

    fn folder_uses(&self, account: &str) -> Result<Vec<FolderUse>, Failure> {
        if account != SAMPLE_ACCOUNTS[SAMPLE_OWN] {
            return Ok(Vec::new());
        }
        let state = self.state();
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        Ok(state
            .folders
            .iter()
            .enumerate()
            .map(|(at, f)| FolderUse {
                id: f.id.clone(),
                path: f.name.clone(),
                system: false,
                messages: count(state.filed.iter().filter(|(id, _)| *id == f.id).count()),
                subfolders: count(
                    state.folders[at + 1..]
                        .iter()
                        .take_while(|under| under.depth > f.depth)
                        .filter(|under| under.depth == f.depth + 1)
                        .count(),
                ),
                rules: state
                    .filters
                    .iter()
                    .filter(|rule| rule.folder == f.id)
                    .map(|rule| rule.name.clone())
                    .collect(),
            })
            .collect())
    }

    fn folder_remove_empty(&self, id: &str) -> Result<(), Failure> {
        let uses = self.folder_uses(SAMPLE_ACCOUNTS[SAMPLE_OWN])?;
        let found = uses.iter().find(|f| f.id == id).ok_or("Pasta não encontrada")?;
        match found.kept() {
            Some(why) => Err(format!("a pasta fica: {why}")),
            None => self.folder_delete(id),
        }
    }

    fn contact_phones(&self, _: &str) -> Result<Vec<ContactPhones>, Failure> {
        Ok(self.state().phones.clone())
    }

    fn clean_phones(&self, id: &str) -> Result<Vec<Repeat>, Failure> {
        let mut state = self.state();
        let contact = state
            .phones
            .iter_mut()
            .find(|c| c.id == id && !c.repeats.is_empty())
            .ok_or("o contato não tem telefone repetido")?;
        let gone = std::mem::take(&mut contact.repeats);
        contact.phones.retain(|p| gone.iter().all(|r| !r.gone.contains(p)));
        Ok(gone)
    }

    /// The sample's own folders are all of one account, and so are its filters.
    fn filters(&self, account: &str) -> Result<Vec<Filter>, Failure> {
        if account == SAMPLE_ACCOUNTS[SAMPLE_OWN] {
            Ok(self.state().filters.clone())
        } else {
            Ok(Vec::new())
        }
    }

    fn filter_new(&self, new: &NewFilter) -> Result<String, Failure> {
        let mut state = self.state();
        if !state.folders.iter().any(|f| f.id == new.folder) {
            return Err("Pasta não encontrada".into());
        }
        let id = format!("filter-{}", state.next_id);
        state.next_id += 1;
        state.filters.push(Filter {
            id: id.clone(),
            name: new.name.clone(),
            enabled: true,
            when: new.when.clone(),
            unless: new.unless.clone(),
            folder: new.folder.clone(),
            keep: new.keep,
            also: Vec::new(),
        });
        Ok(id)
    }

    fn filter_delete(&self, id: &str, _: bool) -> Result<(), Failure> {
        let mut state = self.state();
        let before = state.filters.len();
        state.filters.retain(|f| f.id != id);
        if state.filters.len() == before {
            Err("Filtro não encontrado".into())
        } else {
            Ok(())
        }
    }
}

impl SampleState {
    /// Takes the messages `ids` out of every list.
    fn take(&mut self, ids: &[String]) -> Vec<Message> {
        let mut moving = Vec::new();
        for list in [&mut self.inbox, &mut self.sent, &mut self.archive, &mut self.trash] {
            let (gone, kept) = std::mem::take(list).into_iter().partition(|m| ids.contains(&m.id));
            *list = kept;
            moving.extend::<Vec<Message>>(gone);
        }
        let (gone, kept) = std::mem::take(&mut self.filed)
            .into_iter()
            .partition(|(_, m)| ids.contains(&m.id));
        self.filed = kept;
        moving.extend(gone.into_iter().map(|(_, m): (String, Message)| m));
        moving
    }
}

/// Whether a folder id is an account's row (`a1`), not a folder.
fn is_account_row(id: &str) -> bool {
    id.strip_prefix('a')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// A few events in `today`'s week, in Brazilian Portuguese.
fn sample_events(today: NaiveDate) -> Vec<Event> {
    let at = |days: i64, hour: u32, minute: u32| {
        (today + Duration::days(days)).and_time(NaiveTime::from_hms_opt(hour, minute, 0).unwrap_or_default())
    };
    let event = |id: &str, title: &str, start, end, location: &str, all_day| Event {
        id: id.into(),
        title: title.into(),
        start,
        end,
        location: location.into(),
        all_day,
    };
    vec![
        event(
            "s1",
            "Reunião com a Marina",
            at(0, 10, 0),
            at(0, 11, 0),
            "Sala grande",
            false,
        ),
        event(
            "s2",
            "Almoço de domingo",
            at(1, 12, 30),
            at(1, 14, 0),
            "Casa da mãe",
            false,
        ),
        event("s3", "Revisão do contrato", at(0, 15, 0), at(0, 16, 30), "", false),
        event(
            "s4",
            "Dentista",
            at(-1, 15, 0),
            at(-1, 16, 0),
            "Consultório da Dra. Paula",
            false,
        ),
        event("s5", "Feriado", at(2, 0, 0), at(3, 0, 0), "", true),
    ]
}
