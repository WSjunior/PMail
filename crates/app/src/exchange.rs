//! The Exchange account as a [`Mailbox`]: each call goes through `pmail-ews`'s client and its answer is mapped to the
//! window's types. Times cross over in the person's local time zone.

use std::sync::Arc;

use chrono::{DateTime, Local, NaiveDateTime, TimeZone as _, Utc};
use pmail_core::{Attachment, Category, Message, Section, Sender};
use pmail_ews::client::{self, Client};
use pmail_ews::{config, folders, mail::Mail, soap};

use crate::body;
use crate::source::{
    Accounts, Act, Draft, Event, Failure, Folder, Listing, Mailbox, NewEvent, Place, Respond, Server, ServerForm,
};

pub struct Exchange {
    client: Client,
    /// The address the account signs in as, the sidebar's account name.
    name: String,
}

impl Exchange {
    /// The account in the account file.
    ///
    /// # Errors
    /// `pmail_ews::Error::Unconfigured` with no account file, else why the file did not load.
    pub fn load() -> Result<Self, pmail_ews::Error> {
        let account = config::load()?;
        let name = account.username.rsplit('\\').next().unwrap_or_default().to_owned();
        Ok(Self {
            client: Client::new(account),
            name,
        })
    }
}

impl Mailbox for Exchange {
    fn accounts(&self) -> Vec<String> {
        vec![self.name.clone()]
    }

    fn live(&self) -> bool {
        true
    }

    fn folders(&self) -> Result<Vec<Folder>, Failure> {
        Ok(self.client.folders().map_err(say)?.into_iter().map(folder).collect())
    }

    fn list(&self, place: &Place, limit: u32) -> Result<Listing, Failure> {
        let Some(name) = folder_of(place) else {
            return Ok(Listing::default());
        };
        let listing = self.client.list(&name, limit).map_err(say)?;
        let messages = listing
            .messages
            .into_iter()
            .map(|m| message(m, &self.name))
            .filter(|m| match place {
                Place::Vip => m.vip,
                Place::Flagged => m.flagged,
                _ => true,
            })
            .collect();
        Ok(Listing {
            messages,
            more: listing.more,
        })
    }

    fn body(&self, id: &str) -> Result<String, Failure> {
        self.client.body(id).map_err(say)
    }

    fn attachment(&self, id: &str) -> Result<Vec<u8>, Failure> {
        self.client.attachment(id).map(|file| file.content).map_err(say)
    }

    fn act(&self, act: &Act, ids: &[String]) -> Result<Vec<String>, Failure> {
        self.client.act(&verb(act), ids).map_err(say)
    }

    fn send(&self, draft: &Draft) -> Result<(), Failure> {
        self.client.send(outgoing(draft)).map_err(say)
    }

    fn events(&self, from: NaiveDateTime, to: NaiveDateTime) -> Result<Vec<Event>, Failure> {
        let events = self.client.calendar(&utc(from)?, &utc(to)?).map_err(say)?;
        events.into_iter().map(event).collect()
    }

    fn create_event(&self, e: &NewEvent) -> Result<String, Failure> {
        let new = soap::NewEvent {
            subject: e.title.clone(),
            start: utc(e.start)?,
            end: utc(e.end)?,
            location: e.location.clone(),
            all_day: e.all_day,
            body: e.notes.clone(),
        };
        self.client.create_event(&new).map_err(say)
    }

    fn delete_event(&self, id: &str) -> Result<(), Failure> {
        self.client.delete_event(id).map_err(say)
    }

    fn folder_new(&self, parent: Option<&str>, name: &str) -> Result<String, Failure> {
        self.client.folder_new(parent.unwrap_or("root"), name).map_err(say)
    }

    fn folder_rename(&self, id: &str, name: &str) -> Result<(), Failure> {
        self.client.folder_rename(id, name).map_err(say)
    }

    fn folder_delete(&self, id: &str) -> Result<(), Failure> {
        self.client.folder_delete(id).map_err(say)
    }
}

/// The account file behind the server settings.
pub struct ExchangeAccounts;

impl ExchangeAccounts {
    /// The form against the saved file: what to write, and the account it signs in as.
    fn settle(form: &ServerForm) -> Result<(config::Settings, config::Account), Failure> {
        let saved = config::saved().map_err(say)?;
        let form = config::Form {
            url: form.url.clone(),
            username: form.user.clone(),
            password: form.password.clone(),
        };
        let settings = config::settle(form, &saved).map_err(say)?;
        let account = config::resolve(&settings).map_err(say)?;
        Ok((settings, account))
    }
}

impl Accounts for ExchangeAccounts {
    fn shown(&self) -> Server {
        let saved = config::saved().unwrap_or_default();
        let shown = config::shown(&saved, &config::secrets(&saved));
        Server {
            url: shown.url,
            user: shown.username,
            has_password: shown.has_password,
        }
    }

    fn check(&self, form: &ServerForm) -> Result<(), Failure> {
        let (_, account) = Self::settle(form)?;
        Client::new(account).check().map_err(say)
    }

    fn save(&self, form: &ServerForm) -> Result<Arc<dyn Mailbox>, Failure> {
        let (settings, account) = Self::settle(form)?;
        Client::new(account).check().map_err(say)?;
        config::save(&config::render(&settings).map_err(say)?).map_err(say)?;
        Ok(Arc::new(Exchange::load().map_err(say)?))
    }
}

#[expect(clippy::needless_pass_by_value, reason = "it stands in for a closure in map_err")]
fn say(error: pmail_ews::Error) -> Failure {
    error.to_string()
}

/// The `pmail-ews` folder a place lists, or none for a place with no messages.
#[must_use]
pub fn folder_of(place: &Place) -> Option<String> {
    Some(match place {
        Place::Inbox | Place::Vip | Place::Flagged | Place::Account(_) => "inbox".into(),
        Place::Sent => "sentitems".into(),
        Place::Archive => "archive".into(),
        Place::Trash => "deleteditems".into(),
        Place::Folder(id) => format!("id:{id}"),
        Place::Calendar => return None,
    })
}

/// The `pmail-ews act` verb for an act.
#[must_use]
pub fn verb(act: &Act) -> String {
    match act {
        Act::Read => "read".into(),
        Act::Unread => "unread".into(),
        Act::Flag => "flag".into(),
        Act::Unflag => "unflag".into(),
        Act::Archive => "archive".into(),
        Act::Trash => "trash".into(),
        Act::Delete => "delete".into(),
        Act::ToInbox => "inbox".into(),
        Act::ToSent => "sent".into(),
        Act::Move(id) => format!("move:{id}"),
    }
}

/// An Exchange message as the list shows it, in `account`.
#[must_use]
pub fn message(m: Mail, account: &str) -> Message {
    let section = match m.day.as_str() {
        "today" => Section::Today,
        "yesterday" => Section::Yesterday,
        _ => Section::Earlier,
    };
    let attachment = (!m.attachment.is_empty()).then_some(Attachment {
        id: m.attachment_id,
        name: m.attachment,
        size: m.attachment_size,
    });
    Message {
        id: m.id,
        from: Sender {
            name: if m.from_name.is_empty() {
                m.from_address.clone()
            } else {
                m.from_name
            },
            address: m.from_address,
        },
        account: account.to_owned(),
        subject: m.subject,
        preview: m.preview,
        body: m.body,
        time: m.time,
        date: m.date,
        section,
        category: Category::Primary,
        group: None,
        unread: m.unread,
        vip: false,
        flagged: m.flagged,
        summary: None,
        replies: Vec::new(),
        attachment,
    }
}

fn folder(e: folders::Entry) -> Folder {
    Folder {
        id: e.id,
        name: e.name,
        depth: e.depth,
        unread: e.unread,
    }
}

/// The draft `pmail-ews` sends: the plain body becomes HTML.
#[must_use]
pub fn outgoing(draft: &Draft) -> client::Draft {
    client::Draft {
        to: draft.to.clone(),
        cc: draft.cc.clone(),
        subject: draft.subject.clone(),
        html: body::from_text(&draft.body),
        reply: draft.answers.as_ref().map(|(id, how)| {
            let how = match how {
                Respond::Reply => soap::Respond::Reply,
                Respond::ReplyAll => soap::Respond::ReplyAll,
                Respond::Forward => soap::Respond::Forward,
            };
            (id.clone(), how)
        }),
    }
}

/// An Exchange event in local time.
///
/// # Errors
/// When the server's start or end is not RFC 3339.
pub fn event(e: soap::Event) -> Result<Event, Failure> {
    Ok(Event {
        id: e.id,
        title: e.subject,
        start: if e.all_day { day(&e.start)? } else { local(&e.start)? },
        end: if e.all_day { day(&e.end)? } else { local(&e.end)? },
        location: e.location,
        all_day: e.all_day,
    })
}

/// The midnight an all-day event's boundary stands for. The server writes it as midnight in the event's time zone,
/// turned into UTC, which lands within twelve hours of that day's UTC midnight whatever the zone.
fn day(at: &str) -> Result<NaiveDateTime, Failure> {
    DateTime::parse_from_rfc3339(at)
        .map(|at| {
            (at.with_timezone(&Utc) + chrono::Duration::hours(12))
                .date_naive()
                .and_time(chrono::NaiveTime::MIN)
        })
        .map_err(|e| format!("data inválida do Exchange ({at}): {e}"))
}

fn local(at: &str) -> Result<NaiveDateTime, Failure> {
    DateTime::parse_from_rfc3339(at)
        .map(|at| at.with_timezone(&Local).naive_local())
        .map_err(|e| format!("data inválida do Exchange ({at}): {e}"))
}

fn utc(at: NaiveDateTime) -> Result<DateTime<Utc>, Failure> {
    Local
        .from_local_datetime(&at)
        .earliest()
        .map(|at| at.with_timezone(&Utc))
        .ok_or_else(|| format!("{at} não existe no fuso local"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail(day: &str) -> Mail {
        Mail {
            id: "m1".into(),
            from_name: String::new(),
            from_address: "ana@example.com".into(),
            subject: "Oi".into(),
            day: day.into(),
            ..Mail::default()
        }
    }

    #[test]
    fn a_message_from_yesterday_sits_in_yesterday() {
        assert_eq!(message(mail("yesterday"), "conta").section, Section::Yesterday);
    }

    #[test]
    fn a_sender_without_a_name_shows_the_address() {
        assert_eq!(message(mail("today"), "conta").from.name, "ana@example.com");
    }

    #[test]
    fn moving_to_a_folder_names_its_id() {
        assert_eq!(verb(&Act::Move("abc".into())), "move:abc");
    }

    #[test]
    fn the_trash_lists_deleted_items() {
        assert_eq!(folder_of(&Place::Trash).as_deref(), Some("deleteditems"));
    }

    #[test]
    fn a_reply_keeps_the_message_it_answers() {
        let draft = Draft {
            to: "a@b.c".into(),
            answers: Some(("m1".into(), Respond::ReplyAll)),
            ..Draft::default()
        };

        assert!(matches!(outgoing(&draft).reply, Some((id, soap::Respond::ReplyAll)) if id == "m1"));
    }

    fn all_day(start: &str, end: &str) -> soap::Event {
        soap::Event {
            id: "e1".into(),
            change_key: String::new(),
            subject: "Feriado".into(),
            start: start.into(),
            end: end.into(),
            location: String::new(),
            all_day: true,
            organizer: String::new(),
        }
    }

    fn christmas() -> NaiveDateTime {
        chrono::NaiveDate::from_ymd_opt(2026, 12, 25)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap()
    }

    #[test]
    fn an_all_day_event_from_a_server_in_utc_keeps_its_day() {
        let e = event(all_day("2026-12-25T00:00:00Z", "2026-12-26T00:00:00Z")).unwrap();

        assert_eq!(e.start, christmas());
    }

    #[test]
    fn an_all_day_event_from_a_server_west_of_utc_keeps_its_day() {
        let e = event(all_day("2026-12-25T03:00:00Z", "2026-12-26T03:00:00Z")).unwrap();

        assert_eq!(e.start, christmas());
    }

    #[test]
    fn an_all_day_event_from_a_server_east_of_utc_keeps_its_day() {
        let e = event(all_day("2026-12-24T21:00:00Z", "2026-12-25T21:00:00Z")).unwrap();

        assert_eq!(e.start, christmas());
    }

    #[test]
    fn an_event_time_round_trips_through_utc() {
        let at = chrono::NaiveDate::from_ymd_opt(2026, 12, 14)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        let back = local(&utc(at).unwrap().to_rfc3339()).unwrap();

        assert_eq!(back, at);
    }
}
