//! An IMAP account's server ([`Remote`]): mail over `pmail-imap` (IMAP to read and organise, SMTP to send), and for
//! a Google account also Google Calendar and its contacts over `CardDAV`, all on the one OAuth sign-in.
//!
//! Ids are the server's: a folder by its mailbox name, a message by its UID in that folder.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use chrono::{Local, NaiveDateTime, Offset};
use pmail_core::sync::{Batch, RemoteFolder, Role};
use pmail_core::{Checker, Contact, ContactBatch, Filter, NewFilter, Origin};
use pmail_google::auth::Auth as GoogleAuth;
use pmail_google::calendar::{self, Calendar};
use pmail_google::filters::Filters;
use pmail_imap::{Auth, Imap, Outgoing, Server, Smtp, TokenSource, compose};
use pmail_store::{FolderRow, MessageRow, Opened, Restart, StoredAttachment};

use crate::body;
use crate::remote::{Answering, Moves, NO_FILTERS, Push, Remote, RemoteBook, Synced};
use crate::source::{Act, Draft, Event, Failure, NewEvent, Respond, local_time, say};

/// How many of a folder's newest messages a first sync keeps; older ones come as the list scrolls down to them.
pub const WINDOW: u32 = 500;

/// The address book's name in Contatos.
const GOOGLE_BOOK: &str = "Contatos do Google";

/// What a Google account adds to its mail.
struct Google {
    calendar: Calendar,
    filters: Filters,
    contacts: pmail_carddav::Client,
    book: String,
}

pub struct ImapAccount {
    imap: Imap,
    smtp: Smtp,
    /// The sender, `Name <address>`.
    me: String,
    /// The identity's "Responder para" and "Organização", sent with each message; empty for none.
    reply_to: String,
    organization: String,
    /// Whether the server is Gmail, which files what it sends in Sent by itself (any other server is sent a copy):
    /// asked of the server once.
    gmail: OnceLock<bool>,
    google: Option<Google>,
    /// The Sent folder's name on the server, found with the folders.
    sent: Mutex<Option<String>>,
}

impl ImapAccount {
    /// An IMAP account signing in with a password: `incoming` and `outgoing` with their own users.
    #[must_use]
    pub fn new(me: String, incoming: (Server, Auth), outgoing: (Server, Auth)) -> Self {
        Self {
            imap: Imap::new(incoming.0, incoming.1),
            smtp: Smtp::new(outgoing.0, outgoing.1),
            me,
            reply_to: String::new(),
            organization: String::new(),
            gmail: OnceLock::new(),
            google: None,
            sent: Mutex::new(None),
        }
    }

    /// A Google account: Gmail over IMAP and SMTP with XOAUTH2, its calendar and its contacts, on `auth`'s tokens.
    #[must_use]
    pub fn google(me: String, email: &str, auth: Arc<GoogleAuth>) -> Self {
        let token: TokenSource = {
            let auth = auth.clone();
            Arc::new(move || auth.token().map_err(|e| e.to_string()))
        };
        let oauth = || Auth::OAuth2 {
            user: email.to_owned(),
            token: token.clone(),
        };
        let server = |host: &str, port| Server {
            host: host.into(),
            port,
            security: pmail_imap::Security::Tls,
        };
        Self {
            imap: Imap::new(server("imap.gmail.com", 993), oauth()),
            smtp: Smtp::new(server("smtp.gmail.com", 465), oauth()),
            me,
            reply_to: String::new(),
            organization: String::new(),
            gmail: OnceLock::new(),
            google: Some(Google {
                calendar: Calendar::new(auth.clone()),
                filters: Filters::new(auth),
                contacts: pmail_carddav::Client::new(pmail_carddav::Auth::Bearer(token.clone())),
                book: pmail_carddav::google_book(email),
            }),
            sent: Mutex::new(None),
        }
    }

    /// The identity's "Responder para" and "Organização", sent with each message.
    #[must_use]
    pub fn identity(mut self, reply_to: &str, organization: &str) -> Self {
        reply_to.trim().clone_into(&mut self.reply_to);
        organization.trim().clone_into(&mut self.organization);
        self
    }

    fn google_part(&self) -> Result<&Google, Failure> {
        self.google
            .as_ref()
            .ok_or_else(|| "Esta conta não tem calendário.".to_owned())
    }

    fn gmail_filters(&self) -> Result<&Filters, Failure> {
        self.google
            .as_ref()
            .map(|google| &google.filters)
            .ok_or_else(|| NO_FILTERS.to_owned())
    }

    /// Whether the server is Gmail, by its capabilities (`X-GM-EXT-1`), asked once.
    fn is_gmail(&self) -> Result<bool, Failure> {
        if let Some(&gmail) = self.gmail.get() {
            return Ok(gmail);
        }
        let gmail = self.imap.is_gmail().map_err(say)?;
        Ok(*self.gmail.get_or_init(|| gmail))
    }

    /// The Sent folder's name, from the folders listed last, else from a new listing.
    fn sent_folder(&self) -> Result<Option<String>, Failure> {
        if let Some(sent) = self.sent.lock().unwrap_or_else(PoisonError::into_inner).clone() {
            return Ok(Some(sent));
        }
        self.folders()?;
        Ok(self.sent.lock().unwrap_or_else(PoisonError::into_inner).clone())
    }
}

impl Remote for ImapAccount {
    fn check(&self) -> Result<(), Failure> {
        self.imap.check().map_err(say)?;
        self.smtp.check().map_err(say)
    }

    fn folders(&self) -> Result<Vec<RemoteFolder>, Failure> {
        let folders = self.imap.folders().map_err(say)?;
        let sent = folders
            .iter()
            .find(|f| f.role == Some(Role::Sent))
            .map(|f| f.id.clone());
        *self.sent.lock().unwrap_or_else(PoisonError::into_inner) = sent;
        // Asked on the connection just used, so sending later finds it known.
        let _ = self.is_gmail();
        Ok(folders)
    }

    fn sync(&self, folder: &FolderRow, state: Option<&str>) -> Result<Synced, Failure> {
        match self.imap.sync(&folder.remote_id, state, WINDOW) {
            Ok(batch) => Ok(Synced::Batch(batch)),
            // A new UIDVALIDITY, or a state that does not say which one the UIDs kept belong to: they name nothing.
            Err(pmail_imap::Error::Reset | pmail_imap::Error::State(_)) => Ok(Synced::Reset(Restart::NewIds)),
            Err(e) => Err(say(e)),
        }
    }

    fn older(&self, folder: &FolderRow, count: u32) -> Result<Option<Batch>, Failure> {
        let Some(state) = folder.sync_state.as_deref() else {
            return Ok(None);
        };
        self.imap.older(&folder.remote_id, state, count).map(Some).map_err(say)
    }

    fn open(&self, folder: &FolderRow, message: &MessageRow) -> Result<Opened, Failure> {
        let raw = self.imap.raw(&folder.remote_id, &message.remote_id).map_err(say)?;
        let opened = pmail_imap::open(&raw);
        Ok(Opened {
            text: crate::text::plain(&opened.html),
            html: opened.html,
            to: opened.to,
            cc: opened.cc,
            reply_to: opened.reply_to,
            preview: opened.preview,
            attachments: opened
                .attachments
                .into_iter()
                .map(|a| StoredAttachment {
                    id: a.id,
                    name: a.name,
                    size: a.size,
                })
                .collect(),
        })
    }

    fn origin(&self, folder: &FolderRow, message: &MessageRow) -> Result<Origin, Failure> {
        let checker = if self.is_gmail()? {
            Checker::Gmail
        } else {
            Checker::Other
        };
        let headers = self.imap.headers(&folder.remote_id, &message.remote_id).map_err(say)?;
        Ok(pmail_imap::origin(&headers, checker))
    }

    fn attachment(&self, folder: &FolderRow, message: &MessageRow, id: &str) -> Result<Vec<u8>, Failure> {
        let raw = self.imap.raw(&folder.remote_id, &message.remote_id).map_err(say)?;
        pmail_imap::attachment(&raw, id).ok_or_else(|| "O anexo não está mais na mensagem.".to_owned())
    }

    fn act(&self, act: &Act, moves: &Moves<'_>, ids: &[String]) -> Result<Vec<String>, Failure> {
        let from = &moves.from.remote_id;
        let flag = |read, flagged| {
            self.imap.flag(from, ids, read, flagged).map_err(say)?;
            Ok(ids.to_vec())
        };
        match act {
            Act::Read => flag(Some(true), None),
            Act::Unread => flag(Some(false), None),
            Act::Flag => flag(None, Some(true)),
            Act::Unflag => flag(None, Some(false)),
            Act::Delete => {
                self.imap.delete(from, ids).map_err(say)?;
                Ok(Vec::new())
            }
            Act::Archive | Act::Trash | Act::ToInbox | Act::ToSent | Act::Move(_) => {
                let to = moves.to.ok_or_else(|| "Esta conta não tem essa pasta.".to_owned())?;
                self.imap.move_to(from, ids, &to.remote_id).map_err(say)
            }
        }
    }

    fn send(&self, draft: &Draft, answering: Option<&Answering<'_>>) -> Result<(), Failure> {
        let html = body::from_text(&draft.body);
        let outgoing = Outgoing {
            to: &draft.to,
            cc: &draft.cc,
            subject: &draft.subject,
            html: &html,
            reply_to: &self.reply_to,
            organization: &self.organization,
        };
        let original = match (&draft.answers, answering) {
            (Some((_, how)), Some(a)) => Some((
                respond(*how),
                self.imap.raw(&a.folder.remote_id, &a.message.remote_id).map_err(say)?,
            )),
            _ => None,
        };
        let here = Local::now().offset().fix();
        let composed = compose(
            &self.me,
            &outgoing,
            original.as_ref().map(|(how, raw)| (*how, raw.as_slice())),
            here,
        )
        .map_err(say)?;
        self.smtp
            .send(&composed.raw, &composed.from, &composed.to)
            .map_err(say)?;
        if !self.is_gmail()?
            && let Some(sent) = self.sent_folder()?
        {
            // Sent already: a copy that does not file is no reason to send again.
            if let Err(error) = self.imap.append(&sent, &composed.raw, true) {
                eprintln!("pmail: a cópia em Enviados não foi gravada ({error})");
            }
        }
        Ok(())
    }

    fn calendar(&self) -> bool {
        self.google.is_some()
    }

    fn events(&self, from: NaiveDateTime, to: NaiveDateTime) -> Result<Vec<Event>, Failure> {
        let Some(google) = &self.google else {
            return Ok(Vec::new());
        };
        let (from, to) = (local_time(from)?, local_time(to)?);
        Ok(google
            .calendar
            .events(&from, &to, &Local)
            .map_err(say)?
            .into_iter()
            .map(|e| Event {
                id: e.id,
                title: e.title,
                start: e.start,
                end: e.end,
                location: e.location,
                all_day: e.all_day,
            })
            .collect())
    }

    fn create_event(&self, e: &NewEvent) -> Result<String, Failure> {
        let new = calendar::NewEvent {
            title: e.title.clone(),
            start: e.start,
            end: e.end,
            location: e.location.clone(),
            all_day: e.all_day,
            notes: e.notes.clone(),
        };
        self.google_part()?.calendar.create(&new, &Local).map_err(say)
    }

    fn delete_event(&self, id: &str) -> Result<(), Failure> {
        self.google_part()?.calendar.delete(id).map_err(say)
    }

    fn folder_new(&self, parent: Option<&FolderRow>, name: &str) -> Result<String, Failure> {
        self.imap
            .create_folder(parent.map(|p| p.remote_id.as_str()), name)
            .map_err(say)
    }

    fn folder_rename(&self, folder: &FolderRow, name: &str) -> Result<(), Failure> {
        self.imap.rename_folder(&folder.remote_id, name).map(drop).map_err(say)
    }

    fn folder_delete(&self, folder: &FolderRow) -> Result<(), Failure> {
        self.imap.delete_folder(&folder.remote_id).map_err(say)
    }

    /// Gmail's filters name a label where IMAP names a mailbox: the same name, in modified UTF-7.
    fn filters(&self) -> Result<Vec<Filter>, Failure> {
        let filters = self.gmail_filters()?;
        let mailboxes = self.folders()?;
        let mut listed = filters.list().map_err(say)?;
        for filter in &mut listed {
            if let Some(mailbox) = mailboxes.iter().find(|m| pmail_imap::decoded(&m.id) == filter.folder) {
                filter.folder.clone_from(&mailbox.id);
            }
        }
        Ok(listed)
    }

    fn filter_new(&self, new: &NewFilter) -> Result<String, Failure> {
        let new = NewFilter {
            folder: pmail_imap::decoded(&new.folder),
            ..new.clone()
        };
        self.gmail_filters()?.create(&new).map_err(say)
    }

    fn filter_delete(&self, id: &str, _: bool) -> Result<(), Failure> {
        self.gmail_filters()?.delete(id).map_err(say)
    }

    fn watch(&self, timeout: Duration, told: &mut dyn FnMut(Push) -> bool) -> Result<(), Failure> {
        let changed = self
            .imap
            .idle("INBOX", timeout, &mut || {
                told(Push::Account);
            })
            .map_err(say)?;
        if changed {
            told(Push::Account);
        }
        Ok(())
    }

    fn pushes(&self) -> bool {
        true
    }

    fn book(&self) -> Option<RemoteBook> {
        self.google.as_ref().map(|g| RemoteBook {
            name: GOOGLE_BOOK.into(),
            url: g.book.clone(),
            writable: true,
        })
    }

    fn sync_contacts(&self, state: Option<&str>, known: &[(String, String)]) -> Result<ContactBatch, Failure> {
        let Some(google) = &self.google else {
            return Ok(ContactBatch::default());
        };
        google.contacts.sync(&google.book, state, known).map_err(say)
    }

    fn put_contact(
        &self,
        contact: &Contact,
        id: Option<&str>,
        etag: Option<&str>,
    ) -> Result<(String, String), Failure> {
        let google = self
            .google
            .as_ref()
            .ok_or_else(|| "Este catálogo é só para leitura.".to_owned())?;
        // Google takes vCard 3.0 only.
        let version = pmail_core::vcard::Version::V3;
        google
            .contacts
            .put(&google.book, contact, id, etag, version)
            .map_err(say)
    }

    fn delete_contact(&self, id: &str, etag: Option<&str>) -> Result<(), Failure> {
        let google = self
            .google
            .as_ref()
            .ok_or_else(|| "Este catálogo é só para leitura.".to_owned())?;
        google.contacts.delete(id, etag).map_err(say)
    }
}

fn respond(how: Respond) -> pmail_imap::Respond {
    match how {
        Respond::Reply => pmail_imap::Respond::Reply,
        Respond::ReplyAll => pmail_imap::Respond::ReplyAll,
        Respond::Forward => pmail_imap::Respond::Forward,
    }
}
