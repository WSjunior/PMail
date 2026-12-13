//! Where the window's mail and calendar come from: a [`Mailbox`] the window calls off the UI thread.
//!
//! Two answer it: [`Sample`], an in-memory mailbox the app shows with no account (and the UI tests drive), and the
//! Exchange account (`crate::exchange`). Every call blocks; the window runs it on the background executor.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone as _};
use pmail_core::{Message, Section, Sender};

use crate::sample;

/// A place the sidebar opens.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    /// 0 for a top folder.
    pub depth: u32,
    pub unread: u32,
}

/// A place's messages, newest first, and whether older ones are left.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub messages: Vec<Message>,
    pub more: bool,
}

/// What a toolbar button or a shortcut does to messages.
#[derive(Debug, Clone, PartialEq, Eq)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Respond {
    Reply,
    ReplyAll,
    Forward,
}

/// A message to send.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    /// Comma-separated addresses, as typed.
    pub to: String,
    pub cc: String,
    pub subject: String,
    /// Plain text; the sender turns it into HTML.
    pub body: String,
    pub answers: Option<(String, Respond)>,
}

/// One calendar event, in the person's local time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    pub title: String,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub location: String,
    pub all_day: bool,
}

/// An event to create; the calendar gives it its id.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// message a new one), none for deleted ones.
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
}

/// The server settings' form, as typed: an empty password keeps the saved one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerForm {
    pub url: String,
    pub user: String,
    pub password: String,
}

/// What the server settings show of the saved account: never the password.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Server {
    pub url: String,
    pub user: String,
    pub has_password: bool,
}

/// What a sign-in ends with: every account's mail.
pub type Opened = Pin<Box<dyn Future<Output = Result<Arc<dyn Mailbox>, Failure>> + Send>>;

/// A Google sign-in waiting for the browser.
pub struct GoogleSignIn {
    /// Google's sign-in page, for the browser.
    pub url: String,
    /// Ends when the browser comes back: every account's mail, the new one with them.
    pub done: Opened,
    /// Stops the wait: `done` then ends with the cancellation.
    pub cancel: Box<dyn Fn() + Send + Sync>,
}

/// The accounts kept on this computer, behind the settings: Thunderbird tests a server's address, user and password
/// by signing in before it keeps them, and adds a Google account through Google's sign-in in the browser.
pub trait Accounts: Send + Sync + 'static {
    /// The saved account, or an empty form when there is none.
    fn shown(&self) -> Server;
    /// Signs in with the form.
    ///
    /// # Errors
    /// Why the server or the form refused.
    fn check(&self, form: &ServerForm) -> Result<(), Failure>;
    /// Signs in with the form, then writes it as the account; the mailbox it opens.
    ///
    /// # Errors
    /// Why the server or the form refused, or the file would not write.
    fn save(&self, form: &ServerForm) -> Result<Arc<dyn Mailbox>, Failure>;
    /// The Google account kept, by its address.
    fn google(&self) -> Option<String>;
    /// Starts signing in to Google as `address`, by the person named `name`.
    ///
    /// # Errors
    /// Why the sign-in could not start: this build has no OAuth client, or no local port is free.
    fn google_begin(&self, name: &str, address: &str) -> Result<GoogleSignIn, Failure>;
    /// Forgets the Google account; every other account's mail.
    ///
    /// # Errors
    /// Why the keyring or the account file refused.
    fn google_disconnect(&self) -> Result<Arc<dyn Mailbox>, Failure>;
}

/// The sample mailbox: the fixed inbox, mail moved and sent while the app runs, and a week of events around `today`.
pub struct Sample {
    state: Mutex<SampleState>,
}

struct SampleState {
    inbox: Vec<Message>,
    sent: Vec<Message>,
    archive: Vec<Message>,
    trash: Vec<Message>,
    /// Folders made while the app runs, and what was moved into each.
    folders: Vec<Folder>,
    filed: Vec<(String, Message)>,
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
                events: sample_events(today),
                next_id: 1,
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, SampleState> {
        // A panic while holding the lock leaves plain data behind, still usable.
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Mailbox for Sample {
    fn accounts(&self) -> Vec<String> {
        vec!["Pessoal".into(), "Trabalho".into(), "Projetos".into()]
    }

    fn live(&self) -> bool {
        false
    }

    fn folders(&self) -> Result<Vec<Folder>, Failure> {
        Ok(self.state().folders.clone())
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
            Place::Calendar => Vec::new(),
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
                    // Deleted at once: nowhere.
                    _ => return Ok(Vec::new()),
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
                account: "Pessoal".into(),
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
                unread: 0,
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
