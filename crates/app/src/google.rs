//! The Google account as a [`Mailbox`]: Gmail through `pmail-google`'s IMAP and SMTP, Google Calendar through its
//! REST API. Times cross over in the person's local time zone.

use chrono::{Local, NaiveDateTime};
use pmail_google::gmail::{self, Where};
use pmail_google::send::{self, Outgoing};
use pmail_google::{Google, calendar, mime};

use crate::body;
use crate::source::{Act, Draft, Event, Failure, Folder, Listing, Mailbox, NewEvent, Place, Respond, local_time, say};

pub struct GoogleMail {
    google: Google,
}

impl GoogleMail {
    #[must_use]
    pub fn new(google: Google) -> Self {
        Self { google }
    }

    fn raw(&self, id: &str) -> Result<Vec<u8>, Failure> {
        self.google.gmail.raw(id).map_err(say)
    }
}

impl Mailbox for GoogleMail {
    fn accounts(&self) -> Vec<String> {
        vec![self.google.email.clone()]
    }

    fn live(&self) -> bool {
        true
    }

    fn folders(&self) -> Result<Vec<Folder>, Failure> {
        Ok(self
            .google
            .gmail
            .labels()
            .map_err(say)?
            .into_iter()
            .map(|(label, unread)| Folder {
                id: label.raw,
                name: label.name,
                depth: label.depth,
                unread,
            })
            .collect())
    }

    fn list(&self, place: &Place, limit: u32) -> Result<Listing, Failure> {
        let Some(at) = where_of(place) else {
            return Ok(Listing::default());
        };
        let (messages, more) = self.google.gmail.list(&at, limit).map_err(say)?;
        let messages = messages.into_iter().filter(|m| place.shows(m)).collect();
        Ok(Listing { messages, more })
    }

    fn body(&self, id: &str) -> Result<String, Failure> {
        Ok(mime::page(&self.raw(id)?))
    }

    fn attachment(&self, id: &str) -> Result<Vec<u8>, Failure> {
        let (message, name) = gmail::attachment_id(id).ok_or_else(|| format!("anexo desconhecido: {id}"))?;
        mime::file(&self.raw(message)?, name).ok_or_else(|| format!("{name} não está mais na mensagem"))
    }

    fn act(&self, act: &Act, ids: &[String]) -> Result<Vec<String>, Failure> {
        self.google.gmail.act(&verb(act), ids).map_err(say)
    }

    fn send(&self, draft: &Draft) -> Result<(), Failure> {
        let html = body::from_text(&draft.body);
        let outgoing = Outgoing {
            to: &draft.to,
            cc: &draft.cc,
            subject: &draft.subject,
            html: &html,
        };
        let answers = draft.answers.as_ref().map(|(id, how)| (respond(*how), id.as_str()));
        self.google.send(&outgoing, answers).map_err(say)
    }

    fn events(&self, from: NaiveDateTime, to: NaiveDateTime) -> Result<Vec<Event>, Failure> {
        let (from, to) = (local_time(from)?, local_time(to)?);
        Ok(self
            .google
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
        self.google.calendar.create(&new, &Local).map_err(say)
    }

    fn delete_event(&self, id: &str) -> Result<(), Failure> {
        self.google.calendar.delete(id).map_err(say)
    }

    fn folder_new(&self, parent: Option<&str>, name: &str) -> Result<String, Failure> {
        self.google.gmail.label_new(parent, name).map_err(say)
    }

    fn folder_rename(&self, id: &str, name: &str) -> Result<(), Failure> {
        self.google.gmail.label_rename(id, name).map_err(say)
    }

    fn folder_delete(&self, id: &str) -> Result<(), Failure> {
        self.google.gmail.label_delete(id).map_err(say)
    }
}

/// The Gmail mailbox a place lists, or none for a place with no messages. The VIPs and flagged messages are the
/// inbox's, as for Exchange.
#[must_use]
pub fn where_of(place: &Place) -> Option<Where> {
    Some(match place {
        Place::Inbox | Place::Vip | Place::Flagged | Place::Account(_) => Where::Inbox,
        Place::Sent => Where::Sent,
        Place::Archive => Where::Archive,
        Place::Trash => Where::Trash,
        Place::Folder(raw) => Where::Label(raw.clone()),
        Place::Calendar => return None,
    })
}

/// The Gmail action for an act.
#[must_use]
pub fn verb(act: &Act) -> gmail::Act {
    match act {
        Act::Read => gmail::Act::Read,
        Act::Unread => gmail::Act::Unread,
        Act::Flag => gmail::Act::Flag,
        Act::Unflag => gmail::Act::Unflag,
        Act::Archive => gmail::Act::Archive,
        Act::Trash => gmail::Act::Trash,
        Act::Delete => gmail::Act::Delete,
        Act::ToInbox => gmail::Act::ToInbox,
        Act::ToSent => gmail::Act::ToSent,
        Act::Move(raw) => gmail::Act::Move(raw.clone()),
    }
}

fn respond(how: Respond) -> send::Respond {
    match how {
        Respond::Reply => send::Respond::Reply,
        Respond::ReplyAll => send::Respond::ReplyAll,
        Respond::Forward => send::Respond::Forward,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_archive_lists_all_mail_without_the_inbox() {
        assert_eq!(where_of(&Place::Archive), Some(Where::Archive));
    }

    #[test]
    fn a_folder_is_the_label_of_its_id() {
        assert_eq!(
            where_of(&Place::Folder("Fam&AO0-lia".into())),
            Some(Where::Label("Fam&AO0-lia".into()))
        );
    }

    #[test]
    fn moving_to_a_folder_files_it_under_its_label() {
        assert_eq!(verb(&Act::Move("Viagem".into())), gmail::Act::Move("Viagem".into()));
    }
}
