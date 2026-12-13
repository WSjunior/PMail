//! An Exchange mailbox as the app reaches it: each call posts its EWS requests through one signed-in
//! [`Session`] and answers typed values. The `pmail-ews` command prints the same values as JSON.

use std::str::FromStr;

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::mail::{Mail, addresses};
use crate::soap::{self, Change, Event, NewEvent, Outgoing, Place, Reference, Respond};
use crate::transport::Session;
use crate::{Error, config, folders, html};

/// The folder Outlook archives to, a top folder beside the inbox rather than one Exchange names.
const ARCHIVE: &str = "Archive";

/// A folder's newest messages, and whether older ones are left.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Listing {
    pub messages: Vec<Mail>,
    pub more: bool,
}

/// What can be done to messages: the verbs `pmail-ews act` takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Read,
    Unread,
    Flag,
    Unflag,
    /// At once, without Deleted Items.
    Delete,
    /// To the Archive beside the inbox.
    Archive,
    /// To Deleted Items.
    Trash,
    /// Back to the inbox.
    Inbox,
    /// Back to Sent Items.
    Sent,
    /// To the folder with this id.
    Move(String),
}

impl FromStr for Action {
    type Err = Error;

    /// `read`, `unread`, `flag`, `unflag`, `delete`, `archive`, `trash`, `inbox`, `sent` or `move:` and a folder id.
    fn from_str(verb: &str) -> Result<Self, Error> {
        Ok(match verb {
            "read" => Self::Read,
            "unread" => Self::Unread,
            "flag" => Self::Flag,
            "unflag" => Self::Unflag,
            "delete" => Self::Delete,
            "archive" => Self::Archive,
            "trash" => Self::Trash,
            "inbox" => Self::Inbox,
            "sent" => Self::Sent,
            _ => match verb.strip_prefix("move:") {
                Some(id) if !id.is_empty() => Self::Move(id.to_owned()),
                _ => return Err(Error::Config(format!("ação desconhecida: {verb}"))),
            },
        })
    }
}

/// A message to send, as the compose window holds it.
#[derive(Debug, Clone, Default)]
pub struct Draft {
    /// Recipients' line, comma- or semicolon-separated, `Name <address>` allowed.
    pub to: String,
    pub cc: String,
    pub subject: String,
    /// The body as the compose editor writes it.
    pub html: String,
    /// The message this one replies to or forwards, by id.
    pub reply: Option<(String, Respond)>,
}

impl Draft {
    /// Whether the draft can go: it needs a recipient.
    ///
    /// # Errors
    /// [`Error::Config`] when the `to` line holds no address.
    pub fn check(&self) -> Result<(), Error> {
        if addresses(&self.to).is_empty() {
            return Err(Error::Config("o rascunho não tem destinatário".into()));
        }
        Ok(())
    }
}

/// An Exchange account, signed in afresh on each request.
pub struct Client {
    session: Session,
}

impl Client {
    #[must_use]
    pub fn new(account: config::Account) -> Self {
        Self {
            session: Session::new(account),
        }
    }

    /// The account in the account file.
    ///
    /// # Errors
    /// [`Error::Unconfigured`] with no account file, [`Error::Config`] for one that lacks a key.
    pub fn load() -> Result<Self, Error> {
        Ok(Self::new(config::load()?))
    }

    /// Signs in: reads the inbox's newest message, the cheapest call that needs the user, the password and the
    /// mailbox.
    ///
    /// # Errors
    /// [`Error::Auth`] for refused credentials, [`Error::Http`] or [`Error::Server`] for the rest.
    pub fn check(&self) -> Result<(), Error> {
        soap::parse_find(&self.post(&soap::find(&Place::Known("inbox"), 1))?).map(|_| ())
    }

    /// A folder's newest `limit` messages: `inbox`, `sentitems`, `drafts`, `deleteditems`, `junkemail`, `archive`,
    /// or `id:` and a folder id from [`Client::folders`]. The Sent folder lists each message by whom it went to.
    ///
    /// # Errors
    /// [`Error::Config`] for an unknown folder, else what the server answered.
    pub fn list(&self, folder: &str, limit: u32) -> Result<Listing, Error> {
        let archive;
        let place = match folder {
            "inbox" | "sentitems" | "drafts" | "deleteditems" | "junkemail" => Place::Known(folder),
            "archive" => match self.archive_id()? {
                Some(id) => {
                    archive = id;
                    Place::Id(&archive)
                }
                // A mailbox nobody archived from yet has no Archive: an empty folder, not an error.
                None => return Ok(Listing::default()),
            },
            _ => match folder.strip_prefix("id:") {
                Some(id) if !id.is_empty() => Place::Id(id),
                _ => return Err(Error::Config(format!("pasta desconhecida: {folder}"))),
            },
        };
        let page = soap::parse_find(&self.post(&soap::find(&place, limit))?)?;
        let items = if page.ids.is_empty() {
            Vec::new()
        } else {
            soap::parse_items(&self.post(&soap::get_items(&page.ids))?)?
        };
        let now = chrono::Local::now();
        let messages = items
            .into_iter()
            .map(|mut item| {
                if folder == "sentitems" {
                    item.from_name = std::mem::take(&mut item.to_name);
                    item.from_address = std::mem::take(&mut item.to_address);
                }
                Mail::new(item, &now)
            })
            .collect();
        Ok(Listing {
            messages,
            more: page.more,
        })
    }

    /// The mailbox's own mail folders in the sidebar's order, without the ones the sidebar has a row for (Inbox,
    /// Sent, Archive…) and without what lies in Deleted Items.
    ///
    /// # Errors
    /// What the server answered.
    pub fn folders(&self) -> Result<Vec<folders::Entry>, Error> {
        // Deleted Items comes first: every mailbox has it, so it is the first id answered.
        let mut hidden = soap::parse_known(&self.post(&soap::known_folders(&[
            "deleteditems",
            "inbox",
            "sentitems",
            "drafts",
            "junkemail",
            "outbox",
        ]))?)?;
        hidden.extend(self.archive_id()?);
        let all = soap::parse_folders(&self.post(&soap::folders())?)?;
        let gone: Vec<String> = hidden.first().cloned().into_iter().collect();
        Ok(folders::tree(all, &hidden, &gone))
    }

    /// The message's HTML as the page the reading pane shows: cleaned of scripts and redirects, its inline
    /// pictures drawn from its attachments.
    ///
    /// # Errors
    /// What the server answered.
    pub fn body(&self, id: &str) -> Result<String, Error> {
        let body = soap::parse_body(&self.post(&soap::get_body(id))?)?;
        let pictures = if body.inline.is_empty() {
            Vec::new()
        } else {
            soap::parse_attachments(&self.post(&soap::get_attachments(&body.inline))?)?
        };
        Ok(html::page(&body.html, &pictures))
    }

    /// An attachment's file, by the id the message's listing gave it.
    ///
    /// # Errors
    /// What the server answered.
    pub fn attachment(&self, id: &str) -> Result<soap::File, Error> {
        soap::parse_file(&self.post(&soap::get_attachments(&[id.to_owned()]))?)
    }

    /// Does `verb` (an [`Action`]) to the messages; the ids they have afterwards, in the same order: new ones when
    /// they moved to another folder, none when they were deleted.
    ///
    /// # Errors
    /// [`Error::Config`] for an unknown verb or no ids, [`Error::Server`] when the mailbox has no Archive to
    /// archive to, else what the server answered.
    pub fn act(&self, verb: &str, ids: &[String]) -> Result<Vec<String>, Error> {
        if ids.is_empty() {
            return Err(Error::Config("nenhuma mensagem".into()));
        }
        let action: Action = verb.parse()?;
        let change = match action {
            Action::Read => Some(Change::Read(true)),
            Action::Unread => Some(Change::Read(false)),
            Action::Flag => Some(Change::Flag(true)),
            Action::Unflag => Some(Change::Flag(false)),
            _ => None,
        };
        if let Some(change) = change {
            soap::parse_done(&self.post(&soap::update(ids, change))?, "UpdateItemResponseMessage")?;
            return Ok(ids.to_vec());
        }
        let archive;
        let to = match &action {
            Action::Delete => {
                soap::parse_done(&self.post(&soap::delete_items(ids))?, "DeleteItemResponseMessage")?;
                return Ok(Vec::new());
            }
            Action::Trash => Place::Known("deleteditems"),
            Action::Inbox => Place::Known("inbox"),
            Action::Sent => Place::Known("sentitems"),
            Action::Move(id) => Place::Id(id),
            _ => {
                archive = self
                    .archive_id()?
                    .ok_or_else(|| Error::Server(format!("a caixa não tem a pasta {ARCHIVE}")))?;
                Place::Id(&archive)
            }
        };
        soap::parse_moved(&self.post(&soap::move_items(ids, &to))?, ids)
    }

    /// A mail folder named `name` under `parent`, `root` (beside the inbox) or a folder id; its id.
    ///
    /// # Errors
    /// [`Error::Config`] for a blank name, [`Error::Server`] when a folder there has the name.
    pub fn folder_new(&self, parent: &str, name: &str) -> Result<String, Error> {
        let name = folder_name(name)?;
        let parent = if parent == "root" {
            Place::Known("msgfolderroot")
        } else {
            Place::Id(parent)
        };
        soap::parse_created_folder(&self.post(&soap::create_folder(&parent, name))?)
    }

    /// Renames the folder.
    ///
    /// # Errors
    /// [`Error::Config`] for a blank name, else what the server answered.
    pub fn folder_rename(&self, id: &str, name: &str) -> Result<(), Error> {
        let name = folder_name(name)?;
        soap::parse_done(
            &self.post(&soap::rename_folder(id, name))?,
            "UpdateFolderResponseMessage",
        )
    }

    /// Moves the folder, with its messages and subfolders, to Deleted Items.
    ///
    /// # Errors
    /// What the server answered.
    pub fn folder_delete(&self, id: &str) -> Result<(), Error> {
        soap::parse_done(&self.post(&soap::delete_folder(id))?, "DeleteFolderResponseMessage")
    }

    /// Sends the draft and keeps a copy in Sent Items; a reply or forward goes in the original's conversation.
    ///
    /// # Errors
    /// [`Error::Config`] for a draft with no recipient, else what the server answered.
    pub fn send(&self, draft: Draft) -> Result<(), Error> {
        draft.check()?;
        let reference = match draft.reply {
            Some((id, respond)) => Some(Reference {
                change_key: soap::parse_change_key(&self.post(&soap::change_key(&id))?)?,
                respond,
                id,
            }),
            None => None,
        };
        let message = Outgoing {
            to: addresses(&draft.to),
            cc: addresses(&draft.cc),
            subject: draft.subject,
            html: draft.html,
            reference,
        };
        soap::parse_created(&self.post(&soap::send(&message))?)
    }

    /// The calendar's events overlapping `start..end`, recurring ones as one event per occurrence, at most 500.
    ///
    /// # Errors
    /// What the server answered.
    pub fn calendar(&self, start: &DateTime<Utc>, end: &DateTime<Utc>) -> Result<Vec<Event>, Error> {
        soap::parse_calendar(&self.post(&soap::calendar(start, end))?)
    }

    /// Saves the event in the calendar without inviting anyone; its id.
    ///
    /// # Errors
    /// What the server answered, such as an end before the start.
    pub fn create_event(&self, event: &NewEvent) -> Result<String, Error> {
        soap::parse_created_event(&self.post(&soap::create_event(event))?)
    }

    /// Moves the event to Deleted Items without telling its attendees.
    ///
    /// # Errors
    /// What the server answered.
    pub fn delete_event(&self, id: &str) -> Result<(), Error> {
        soap::parse_done(&self.post(&soap::delete_event(id))?, "DeleteItemResponseMessage")
    }

    fn archive_id(&self) -> Result<Option<String>, Error> {
        soap::parse_folder(&self.post(&soap::find_folder(ARCHIVE))?)
    }

    fn post(&self, soap: &str) -> Result<String, Error> {
        self.session.post(soap)
    }
}

/// A folder's name with its edges trimmed.
///
/// # Errors
/// [`Error::Config`] when nothing is left.
pub fn folder_name(name: &str) -> Result<&str, Error> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::Config("a pasta precisa de um nome".into()));
    }
    Ok(name)
}
