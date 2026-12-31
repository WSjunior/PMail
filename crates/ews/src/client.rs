//! An Exchange mailbox as the app reaches it: each call posts its EWS requests through one signed-in
//! [`Session`] and answers typed values.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use pmail_core::sync::{Batch, RemoteFolder, Role};
use pmail_core::{ContactBatch, ContactChange, ContactPhones, Filter, FolderUse, NewFilter, Origin, Repeat};

use crate::mail::addresses;
pub use crate::open::Opened;
use crate::soap::{self, Change, Event, NewEvent, Outgoing, Place, Reference, Respond};
use crate::transport::{Session, Transport};
use crate::watch::{self, Part, Told};
use crate::{Error, config, contacts, folders, html, open, phones, rules, sync};

/// The folder Outlook archives to, a top folder beside the inbox rather than one Exchange names.
const ARCHIVE: &str = "Archive";

/// The folders Exchange names that a sync looks for, with their roles; the Outbox, with none, is left out.
const KNOWN: [(&str, Option<Role>); 6] = [
    ("inbox", Some(Role::Inbox)),
    ("sentitems", Some(Role::Sent)),
    ("drafts", Some(Role::Drafts)),
    ("deleteditems", Some(Role::Trash)),
    ("junkemail", Some(Role::Junk)),
    ("outbox", None),
];

/// How much longer than asked for a push reply may stay open before its connection counts as dead.
const PUSH_SLACK: Duration = Duration::from_secs(45);

/// What [`Client::act`] does to messages.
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

/// A message to send, as the compose window holds it.
#[derive(Debug, Clone, Default)]
pub struct Draft {
    /// Recipients' line, comma- or semicolon-separated, `Name <address>` allowed.
    pub to: String,
    pub cc: String,
    pub subject: String,
    /// The body as the compose editor writes it.
    pub html: String,
    /// The identity's "Responder para" line, as `to`; empty for none.
    pub reply_to: String,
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

/// The folders a mailbox names, which do not change between syncs: the ids of the ones with a role, and of the ones
/// a sync leaves out (the Outbox).
#[derive(Debug, Clone)]
struct Named {
    roles: Vec<(String, Role)>,
    hidden: Vec<String>,
    /// The Archive Exchange names, when the server has one.
    archive: Option<String>,
}

/// An Exchange account, signed in afresh on each request.
pub struct Client {
    transport: Arc<dyn Transport>,
    /// What [`Client::watch`] waits on: a session of its own, so the wait holds no other call back.
    push: Arc<dyn Transport>,
    /// The push subscription [`Client::watch`] made, while the server keeps it.
    subscription: Mutex<Option<String>>,
    /// What [`Client::remote_folders`] asked for the named folders the first time it got an answer.
    named: Mutex<Option<Named>>,
}

impl Client {
    #[must_use]
    pub fn new(account: config::Account) -> Self {
        let push = Arc::new(Session::new(account.clone()));
        Self::over(Arc::new(Session::new(account)), push)
    }

    /// A client whose requests go through `transport`: a closure stands in for the server in tests.
    #[must_use]
    pub fn with_transport(transport: impl Transport + 'static) -> Self {
        let transport = Arc::new(transport);
        Self::over(transport.clone(), transport)
    }

    fn over(transport: Arc<dyn Transport>, push: Arc<dyn Transport>) -> Self {
        Self {
            transport,
            push,
            subscription: Mutex::new(None),
            named: Mutex::new(None),
        }
    }

    /// Signs in: reads the inbox's newest message, the cheapest call that needs the user, the password and the
    /// mailbox.
    ///
    /// # Errors
    /// [`Error::Auth`] for refused credentials, [`Error::Http`] or [`Error::Server`] for the rest.
    pub fn check(&self) -> Result<(), Error> {
        soap::parse_find(&self.post(&soap::find(&Place::Known("inbox"), 1))?).map(|_| ())
    }

    /// Every mail folder of the mailbox, as a sync keeps them: each with its parent (none for a top folder), counts
    /// and the role of the folders Exchange names. The Outbox and what lies in Deleted Items are left out. A mailbox without a distinguished Archive gets the top folder named Archive as its
    /// archive, the one [`Client::act`] archives to. The named folders are asked for once and kept.
    ///
    /// # Errors
    /// What the server answered; a refused Archive is no error.
    pub fn remote_folders(&self) -> Result<Vec<RemoteFolder>, Error> {
        let Named {
            mut roles,
            hidden,
            archive,
        } = self.named()?;
        let all = soap::parse_folders(&self.post(&soap::folders())?)?;
        let ids: Vec<String> = all.iter().map(|f| f.id.clone()).collect();
        let archive = archive.or_else(|| {
            all.iter()
                .find(|f| !ids.contains(&f.parent) && f.name.eq_ignore_ascii_case(ARCHIVE))
                .map(|f| f.id.clone())
        });
        roles.extend(archive.map(|id| (id, Role::Archive)));
        let gone: Vec<String> = roles
            .iter()
            .filter(|(_, role)| *role == Role::Trash)
            .map(|(id, _)| id.clone())
            .collect();
        Ok(folders::remote(all, &roles, &hidden, &gone))
    }

    /// The message's HTML as the page the reading pane shows: cleaned of scripts and redirects, its inline
    /// pictures drawn from its attachments.
    ///
    /// # Errors
    /// What the server answered.
    pub fn body(&self, id: &str) -> Result<String, Error> {
        let body = soap::parse_body(&self.post(&soap::get_body(id))?)?;
        self.page(&body.html, &body.inline)
    }

    /// The message as the reader shows it: the page [`Client::body`] gives, with the recipients and the files it
    /// carries, in one `GetItem` (and one `GetAttachment` for its inline pictures).
    ///
    /// # Errors
    /// What the server answered.
    pub fn open(&self, id: &str) -> Result<Opened, Error> {
        let (mut opened, inline) = open::parse_message(&self.post(&open::get_message(id))?)?;
        opened.html = self.page(&opened.html, &inline)?;
        Ok(opened)
    }

    /// Who the message is from and to, and what the server found of its sender.
    ///
    /// # Errors
    /// What the server answered.
    pub fn origin(&self, id: &str) -> Result<Origin, Error> {
        open::parse_origin(&self.post(&open::get_origin(id))?)
    }

    /// The HTML as the reading pane's page, the pictures with ids `inline` drawn from the attachments.
    fn page(&self, html: &str, inline: &[String]) -> Result<String, Error> {
        let pictures = if inline.is_empty() {
            Vec::new()
        } else {
            soap::parse_attachments(&self.post(&soap::get_attachments(inline))?)?
        };
        Ok(html::page(html, &pictures))
    }

    /// An attachment's file, by the id the message's listing gave it.
    ///
    /// # Errors
    /// What the server answered.
    pub fn attachment(&self, id: &str) -> Result<soap::File, Error> {
        soap::parse_file(&self.post(&soap::get_attachments(&[id.to_owned()]))?)
    }

    /// Does `action` to the messages; the ids they have afterwards, in the same order: new ones when they moved to
    /// another folder, none when they were deleted.
    ///
    /// # Errors
    /// [`Error::Config`] for no ids, [`Error::Server`] when the mailbox has no Archive to archive to, else what the
    /// server answered.
    pub fn act(&self, action: &Action, ids: &[String]) -> Result<Vec<String>, Error> {
        if ids.is_empty() {
            return Err(Error::Config("nenhuma mensagem".into()));
        }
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
        let to = match action {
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

    /// What each folder outside Deleted Items holds and the rules that name it, as the server has them now.
    ///
    /// # Errors
    /// What the server answered.
    pub fn folder_uses(&self) -> Result<Vec<FolderUse>, Error> {
        self.uses().map(|(uses, _)| uses)
    }

    /// Moves a folder of the person's to Deleted Items if, asked now, the server says it is empty and no rule names
    /// it; then sees that it is there.
    ///
    /// # Errors
    /// [`Error::Server`] with why the folder stays, else what the server answered.
    pub fn folder_remove_empty(&self, id: &str) -> Result<(), Error> {
        let (uses, _) = self.uses()?;
        let found = uses
            .iter()
            .find(|f| f.id == id)
            .ok_or_else(|| Error::Server("a pasta não está mais na caixa".into()))?;
        if let Some(why) = found.kept() {
            return Err(Error::Server(format!("a pasta fica: {why}")));
        }
        self.folder_delete(id)?;
        if self.uses()?.1.iter().any(|gone| gone == id) {
            Ok(())
        } else {
            Err(Error::Server(
                "o servidor aceitou a remoção, mas a pasta não aparece em Itens Excluídos".into(),
            ))
        }
    }

    fn uses(&self) -> Result<(Vec<FolderUse>, Vec<String>), Error> {
        let rules = rules::parse_folders(&self.post(&rules::list())?)?;
        folders::parse_uses(&self.post(&folders::uses())?, &rules)
    }

    /// The inbox rules, in the order the server runs them.
    ///
    /// # Errors
    /// What the server answered.
    pub fn rules(&self) -> Result<Vec<Filter>, Error> {
        rules::parse(&self.post(&rules::list())?)
    }

    /// Creates an inbox rule that runs after the ones there are; its id.
    ///
    /// # Errors
    /// What the server answered, such as Outlook's own rules being in the way.
    pub fn rule_new(&self, new: &NewFilter) -> Result<String, Error> {
        let before = self.rules()?;
        rules::parse_updated(&self.post(&rules::create(new, before.len() + 1))?)?;
        // The server does not answer the new rule's id.
        self.rules()?
            .into_iter()
            .find(|rule| rule.name == new.name && before.iter().all(|b| b.id != rule.id))
            .map(|rule| rule.id)
            .ok_or_else(|| Error::Server("a regra foi aceita, mas não aparece na lista".into()))
    }

    /// Removes the inbox rule.
    ///
    /// # Errors
    /// What the server answered.
    pub fn rule_delete(&self, id: &str, drop_outlook: bool) -> Result<(), Error> {
        rules::parse_updated(&self.post(&rules::delete(id, drop_outlook))?)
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
            reply_to: addresses(&draft.reply_to),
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

    /// One batch of the folder's changes since `state`, or of all its messages without one: at most
    /// [`sync::MAX_CHANGES`], each new or changed message with its headers. Call again with the batch's state while
    /// it says more wait.
    ///
    /// # Errors
    /// [`Error::SyncState`] when the server no longer takes `state` (sync again from none), else what the server
    /// answered.
    pub fn sync_items(&self, folder_id: &str, state: Option<&str>) -> Result<Batch, Error> {
        sync::parse_sync_items(&self.post(&sync::sync_items(&Place::Id(folder_id), state))?)
    }

    /// One batch of the Contacts folder's changes since `state`, or of all its contacts without one, each new or
    /// changed contact with its fields; distribution lists are left out. Call again with the batch's state while it
    /// says more wait.
    ///
    /// # Errors
    /// [`Error::SyncState`] when the server no longer takes `state` (sync again from none), else what the server
    /// answered.
    pub fn contacts(&self, state: Option<&str>) -> Result<ContactBatch, Error> {
        let (pending, state, more) = contacts::parse_sync_contacts(&self.post(&contacts::sync_contacts(state))?)?;
        let mut wanted: Vec<String> = Vec::new();
        for change in &pending {
            if let contacts::Pending::Fetch(id) = change
                && !wanted.contains(id)
            {
                wanted.push(id.clone());
            }
        }
        let mut found = HashMap::new();
        for ids in wanted.chunks(contacts::BATCH) {
            found.extend(contacts::parse_contacts(&self.post(&contacts::get_contacts(ids))?)?);
        }
        let changes = pending
            .into_iter()
            .filter_map(|change| match change {
                // A contact deleted between the sync and the fetch comes back as a removal next time.
                contacts::Pending::Fetch(id) => found.get(&id).cloned().map(ContactChange::Upsert),
                contacts::Pending::Remove(id) => Some(ContactChange::Remove(id)),
            })
            .collect();
        Ok(ContactBatch { changes, state, more })
    }

    /// The phone numbers of every contact in the Contacts folder, with the repeated ones.
    ///
    /// # Errors
    /// What the server answered.
    pub fn contact_phones(&self) -> Result<Vec<ContactPhones>, Error> {
        let mut ids: Vec<String> = Vec::new();
        let mut state = None;
        loop {
            let (pending, next, more) =
                contacts::parse_sync_contacts(&self.post(&contacts::sync_contacts(state.as_deref()))?)?;
            for change in pending {
                match change {
                    contacts::Pending::Fetch(id) if !ids.contains(&id) => ids.push(id),
                    contacts::Pending::Fetch(_) => {}
                    contacts::Pending::Remove(id) => ids.retain(|known| *known != id),
                }
            }
            if !more {
                break;
            }
            state = Some(next);
        }
        let mut found = Vec::with_capacity(ids.len());
        for ids in ids.chunks(contacts::BATCH) {
            found.extend(self.cards(ids)?.into_iter().map(|card| card.phones));
        }
        Ok(found)
    }

    /// Takes the repeated numbers out of a contact, read now, and sees that nothing else of it changed; what went.
    ///
    /// # Errors
    /// [`Error::Server`] when it has none, when it changed meanwhile or when it is not as expected afterwards.
    pub fn clean_phones(&self, id: &str) -> Result<Vec<Repeat>, Error> {
        let before = self.card(id)?;
        let labels: Vec<&str> = before
            .phones
            .repeats
            .iter()
            .flat_map(|r| &r.gone)
            .map(|p| p.label.as_str())
            .collect();
        if labels.is_empty() {
            return Err(Error::Server("o contato não tem telefone repetido".into()));
        }
        soap::parse_done(
            &self.post(&phones::delete(id, &before.change_key, &labels))?,
            "UpdateItemResponseMessage",
        )?;
        phones::verify(&before, &self.card(id)?)?;
        Ok(before.phones.repeats)
    }

    fn card(&self, id: &str) -> Result<phones::Card, Error> {
        self.cards(&[id.to_owned()])?
            .into_iter()
            .next()
            .ok_or_else(|| Error::Server("contato não encontrado".into()))
    }

    fn cards(&self, ids: &[String]) -> Result<Vec<phones::Card>, Error> {
        phones::parse(&self.post(&contacts::get_contacts(ids))?)
    }

    /// The named folders, asked for on the first call and kept once the server answered.
    fn named(&self) -> Result<Named, Error> {
        if let Some(named) = self.named.lock().unwrap_or_else(PoisonError::into_inner).clone() {
            return Ok(named);
        }
        let ids = soap::parse_known_each(&self.post(&soap::known_folders(&KNOWN.map(|(name, _)| name)))?)?;
        let mut roles: Vec<(String, Role)> = Vec::new();
        let mut hidden = Vec::new();
        for ((_, role), id) in KNOWN.iter().zip(ids) {
            match (role, id) {
                (Some(role), Some(id)) => roles.push((id, *role)),
                (None, Some(id)) => hidden.push(id),
                (_, None) => {}
            }
        }
        // `archive` is newer than some servers' schema: one that refuses it has no Archive Exchange names.
        let archive = match self
            .post(&soap::known_folders(&["archive"]))
            .and_then(|r| soap::parse_known(&r))
        {
            Ok(found) => found.into_iter().next(),
            Err(Error::Server(_) | Error::Xml(_)) => None,
            Err(e) => return Err(e),
        };
        let named = Named { roles, hidden, archive };
        *self.named.lock().unwrap_or_else(PoisonError::into_inner) = Some(named.clone());
        Ok(named)
    }

    fn archive_id(&self) -> Result<Option<String>, Error> {
        soap::parse_folder(&self.post(&soap::find_folder(ARCHIVE))?)
    }

    fn post(&self, soap: &str) -> Result<String, Error> {
        self.transport.post(soap).map(soap::legible)
    }

    /// Waits on the server's push for about `open`, telling `told` which folders changed as it happens, until it
    /// answers false. The subscription is made on the first call, and again once the server lost it, which `told`
    /// hears as [`Told::Restarted`]; between two calls the server keeps the events for the next one.
    ///
    /// # Errors
    /// What the server answered; one that has no streaming notifications refuses the subscription.
    pub fn watch(&self, open: Duration, told: &mut dyn FnMut(Told) -> bool) -> Result<(), Error> {
        let mut kept = self.subscription.lock().unwrap_or_else(PoisonError::into_inner);
        let id = if let Some(id) = kept.clone() {
            id
        } else {
            let (id, go_on) = self.subscribe(told)?;
            *kept = Some(id.clone());
            if !go_on {
                return Ok(());
            }
            id
        };
        let mut failed = None;
        let mut lost = false;
        self.push.stream(
            &watch::events(&id, open),
            open + PUSH_SLACK,
            &mut |envelope| match watch::parse_events(envelope) {
                Ok(Part::Folders(folders)) if folders.is_empty() => told(Told::Quiet),
                Ok(Part::Folders(folders)) => told(Told::Folders(folders)),
                Ok(Part::Lost) => {
                    lost = true;
                    false
                }
                Err(e) => {
                    failed = Some(e);
                    false
                }
            },
        )?;
        if lost || failed.is_some() {
            *kept = None;
        }
        if let Some(e) = failed {
            return Err(e);
        }
        if lost {
            *kept = Some(self.subscribe(told)?.0);
        }
        Ok(())
    }

    /// Makes the push subscription and says the watch began anew; its id, and whether `told` goes on.
    fn subscribe(&self, told: &mut dyn FnMut(Told) -> bool) -> Result<(String, bool), Error> {
        let id = watch::parse_subscribe(&self.push.post(&watch::subscribe())?)?;
        Ok((id, told(Told::Restarted)))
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
