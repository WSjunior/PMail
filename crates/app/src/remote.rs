//! What an account's server offers the store and the sync engine, whatever its protocol: its folders and their
//! changes since a sync state, a message's page, the acts on messages, sending, the calendar and the address book.
//!
//! The window never calls a server directly: it reads the store ([`crate::stored`]), and what changes something on
//! the server goes through here first, then into the store.

use std::time::Duration;

use chrono::NaiveDateTime;
use pmail_core::sync::{Batch, RemoteFolder};
use pmail_core::{Contact, ContactBatch, ContactPhones, Filter, FolderUse, NewFilter, Origin, Repeat};
use pmail_store::{FolderRow, MessageRow, Opened, Restart};

use crate::source::{Act, Draft, Event, Failure, NewEvent};

/// An IMAP server has filters only through extensions PMail does not speak.
pub(crate) const NO_FILTERS: &str = "PMail só gerencia filtros de contas Exchange e Google.";

/// What only Exchange says of its folders and labels of its contacts.
pub(crate) const ONLY_EXCHANGE: &str = "PMail só faz isso em contas Exchange.";

/// What one sync call ended with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Synced {
    Batch(Batch),
    /// The state is no longer valid (an IMAP UIDVALIDITY change, an expired EWS sync state): the folder starts over
    /// from no state, its messages kept as the server's ids still name them or not.
    Reset(Restart),
}

/// Where an act takes messages, as the store knows the folders.
pub struct Moves<'a> {
    pub from: &'a FolderRow,
    /// The folder they land in, for an act that moves them; none for one that does not, or when the account has no
    /// folder with that role.
    pub to: Option<&'a FolderRow>,
}

/// A message being answered or forwarded, as the store keeps it.
pub struct Answering<'a> {
    pub folder: &'a FolderRow,
    pub message: &'a MessageRow,
}

/// The address book a server holds.
pub struct RemoteBook {
    pub name: String,
    pub url: String,
    pub writable: bool,
}

/// What a server's push says ([`Remote::watch`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Push {
    /// Nothing changed: the wait only goes on.
    Quiet,
    /// The folders with these remote ids changed.
    Folders(Vec<String>),
    /// The inbox changed, and other folders may have: a server that watches only the inbox, or a watch that began
    /// anew and missed what came before it.
    Account,
}

/// One account's server.
#[expect(
    clippy::missing_errors_doc,
    reason = "every call answers the server's refusal in the window's words"
)]
pub trait Remote: Send + Sync + 'static {
    /// Signs in, to test the settings before keeping them.
    fn check(&self) -> Result<(), Failure>;
    fn folders(&self) -> Result<Vec<RemoteFolder>, Failure>;
    /// One batch of a folder's changes since `state`; none for a first sync.
    fn sync(&self, folder: &FolderRow, state: Option<&str>) -> Result<Synced, Failure>;
    /// The messages just below those kept, for a protocol that keeps a window of the newest (IMAP); none when the
    /// whole folder is kept.
    fn older(&self, folder: &FolderRow, count: u32) -> Result<Option<Batch>, Failure> {
        let _ = (folder, count);
        Ok(None)
    }
    /// A message's page, recipients and attachments.
    fn open(&self, folder: &FolderRow, message: &MessageRow) -> Result<Opened, Failure>;
    /// Who a message is from and to, and what the server found of its sender: what a sync's headers may lack.
    fn origin(&self, folder: &FolderRow, message: &MessageRow) -> Result<Origin, Failure> {
        let _ = (folder, message);
        Err("Esta conta não informa a origem das mensagens.".into())
    }
    fn attachment(&self, folder: &FolderRow, message: &MessageRow, id: &str) -> Result<Vec<u8>, Failure>;
    /// Does `act` to messages of one folder; the ids they have afterwards in the same order, empty for one deleted
    /// or one whose new id the server did not say.
    fn act(&self, act: &Act, moves: &Moves<'_>, ids: &[String]) -> Result<Vec<String>, Failure>;
    /// Sends, from the account's identity, and keeps a copy in Sent where the server does not.
    fn send(&self, draft: &Draft, answering: Option<&Answering<'_>>) -> Result<(), Failure>;
    fn events(&self, from: NaiveDateTime, to: NaiveDateTime) -> Result<Vec<Event>, Failure> {
        let _ = (from, to);
        Ok(Vec::new())
    }
    /// Whether the account has a calendar.
    fn calendar(&self) -> bool {
        false
    }
    fn create_event(&self, event: &NewEvent) -> Result<String, Failure> {
        let _ = event;
        Err("Esta conta não tem calendário.".into())
    }
    fn delete_event(&self, id: &str) -> Result<(), Failure> {
        let _ = id;
        Err("Esta conta não tem calendário.".into())
    }
    /// A new folder under `parent` (none: at the top); its remote id.
    fn folder_new(&self, parent: Option<&FolderRow>, name: &str) -> Result<String, Failure>;
    fn folder_rename(&self, folder: &FolderRow, name: &str) -> Result<(), Failure>;
    fn folder_delete(&self, folder: &FolderRow) -> Result<(), Failure>;
    /// What each folder holds and relies on it, by remote id.
    fn folder_uses(&self) -> Result<Vec<FolderUse>, Failure> {
        Err(ONLY_EXCHANGE.into())
    }
    /// Moves the folder to the trash if the server, asked now, says it may go ([`FolderUse::kept`]).
    fn folder_remove_empty(&self, folder: &FolderRow) -> Result<(), Failure> {
        let _ = folder;
        Err(ONLY_EXCHANGE.into())
    }
    /// The contacts' phone numbers on the server, with the repeated ones.
    fn contact_phones(&self) -> Result<Vec<ContactPhones>, Failure> {
        Err(ONLY_EXCHANGE.into())
    }
    /// Takes the repeated numbers out of one contact; what went.
    fn clean_phones(&self, id: &str) -> Result<Vec<Repeat>, Failure> {
        let _ = id;
        Err(ONLY_EXCHANGE.into())
    }
    /// The filters the server runs on new mail, each folder by its remote id.
    fn filters(&self) -> Result<Vec<Filter>, Failure> {
        Err(NO_FILTERS.into())
    }
    /// Creates a filter that files in the folder with that remote id; its id.
    fn filter_new(&self, new: &NewFilter) -> Result<String, Failure> {
        let _ = new;
        Err(NO_FILTERS.into())
    }
    fn filter_delete(&self, id: &str, drop_outlook: bool) -> Result<(), Failure> {
        let _ = (id, drop_outlook);
        Err(NO_FILTERS.into())
    }
    /// Waits on the server's push (IMAP IDLE, Exchange's streaming notifications) for about `timeout`, telling
    /// `told` what changed as it happens, until it answers false. A server with no push returns at once, and the
    /// engine falls back on the check interval.
    fn watch(&self, timeout: Duration, told: &mut dyn FnMut(Push) -> bool) -> Result<(), Failure> {
        let _ = (timeout, told);
        Ok(())
    }
    /// Whether [`Remote::watch`] really waits.
    fn pushes(&self) -> bool {
        false
    }
    /// The server's address book, if it has one.
    fn book(&self) -> Option<RemoteBook> {
        None
    }
    /// One batch of the address book's changes since `state`. `known` are the ids and versions kept, for a server
    /// that cannot say what changed.
    fn sync_contacts(&self, state: Option<&str>, known: &[(String, String)]) -> Result<ContactBatch, Failure> {
        let _ = (state, known);
        Ok(ContactBatch::default())
    }
    /// Writes a contact on the server; its id and version there.
    fn put_contact(
        &self,
        contact: &Contact,
        id: Option<&str>,
        etag: Option<&str>,
    ) -> Result<(String, String), Failure> {
        let _ = (contact, id, etag);
        Err("Este catálogo é só para leitura.".into())
    }
    fn delete_contact(&self, id: &str, etag: Option<&str>) -> Result<(), Failure> {
        let _ = (id, etag);
        Err("Este catálogo é só para leitura.".into())
    }
}
