//! Where the window's mail and calendar come from: a [`Mailbox`] the window calls off the UI thread.
//!
//! Two answer it: [`Sample`], an in-memory mailbox the app shows with no account (and the UI tests drive), and the
//! Exchange account (`crate::exchange`). Every call blocks; the window runs it on the background executor.

use std::sync::Mutex;

use chrono::{Duration, NaiveDate, NaiveDateTime, NaiveTime};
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
    /// Back to the inbox, from the archive or the trash.
    ToInbox,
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
    fn act(&self, act: &Act, ids: &[String]) -> Result<(), Failure>;
    fn send(&self, draft: &Draft) -> Result<(), Failure>;
    /// The events that overlap `[from, to)`.
    fn events(&self, from: NaiveDateTime, to: NaiveDateTime) -> Result<Vec<Event>, Failure>;
    /// The new event's id.
    fn create_event(&self, event: &NewEvent) -> Result<String, Failure>;
    fn delete_event(&self, id: &str) -> Result<(), Failure>;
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
        Ok(Vec::new())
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
            Place::Folder(_) | Place::Calendar => Vec::new(),
        };
        Ok(Listing { messages, more: false })
    }

    fn body(&self, id: &str) -> Result<String, Failure> {
        let state = self.state();
        [&state.inbox, &state.sent, &state.archive, &state.trash]
            .into_iter()
            .flatten()
            .find(|m| m.id == id)
            .map(|m| crate::body::from_text(&m.body))
            .ok_or_else(|| "Mensagem não encontrada".to_owned())
    }

    fn act(&self, act: &Act, ids: &[String]) -> Result<(), Failure> {
        let mut state = self.state();
        let state = &mut *state;
        match act {
            Act::Read | Act::Unread | Act::Flag | Act::Unflag => {
                for m in [&mut state.inbox, &mut state.sent, &mut state.archive, &mut state.trash]
                    .into_iter()
                    .flatten()
                    .filter(|m| ids.contains(&m.id))
                {
                    match act {
                        Act::Read => m.unread = false,
                        Act::Unread => m.unread = true,
                        Act::Flag => m.flagged = true,
                        _ => m.flagged = false,
                    }
                }
                Ok(())
            }
            Act::Archive | Act::Trash | Act::ToInbox => {
                let mut moving = Vec::new();
                for list in [&mut state.inbox, &mut state.sent, &mut state.archive, &mut state.trash] {
                    let (gone, kept) = std::mem::take(list).into_iter().partition(|m| ids.contains(&m.id));
                    *list = kept;
                    moving.extend::<Vec<Message>>(gone);
                }
                let to = match act {
                    Act::Archive => &mut state.archive,
                    Act::Trash => &mut state.trash,
                    _ => &mut state.inbox,
                };
                to.splice(0..0, moving);
                Ok(())
            }
            Act::Move(_) => Err("A amostra não tem pastas".into()),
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
                section: Section::Today,
                category: pmail_core::Category::Primary,
                group: None,
                unread: false,
                vip: false,
                flagged: false,
                summary: None,
                replies: Vec::new(),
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
