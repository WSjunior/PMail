//! An Exchange account's server ([`Remote`]): each call goes through `pmail-ews`'s client and its answer is mapped
//! to the store's and the window's types. Times cross over in the person's local time zone.

use std::collections::HashSet;
use std::time::Duration;

use chrono::{DateTime, Local, NaiveDateTime, Utc};
use pmail_core::sync::RemoteFolder;
use pmail_core::{ContactBatch, ContactChange, ContactPhones, Filter, FolderUse, NewFilter, Origin, Repeat};
use pmail_ews::client::{self, Action, Client};
use pmail_ews::watch::Told;
use pmail_ews::{config, soap};
use pmail_store::{FolderRow, MessageRow, Opened, Restart, StoredAttachment};

use crate::body;
use crate::remote::{Answering, Moves, Push, Remote, RemoteBook, Synced};
use crate::source::{Act, Draft, Event, Failure, NewEvent, Respond, local_time, say};

pub struct Exchange {
    client: Client,
    /// The identity's "Responder para", sent with each new message; empty for none.
    reply_to: String,
}

impl Exchange {
    /// The account at `url`, signing in as `user` (`DOMAIN\user` or `user`) with `password`.
    #[must_use]
    pub fn new(url: &str, user: &str, password: &str) -> Self {
        Self::over(Client::new(config::Account::new(url, user, password)))
    }

    /// The account `client` reaches.
    #[must_use]
    pub fn over(client: Client) -> Self {
        Self {
            client,
            reply_to: String::new(),
        }
    }

    /// The identity's "Responder para", sent with each new message.
    #[must_use]
    pub fn reply_to(mut self, reply_to: &str) -> Self {
        reply_to.trim().clone_into(&mut self.reply_to);
        self
    }
}

/// The address book's name in Contatos.
const BOOK: &str = "Contatos do Exchange";

impl Remote for Exchange {
    fn check(&self) -> Result<(), Failure> {
        self.client.check().map_err(say)
    }

    fn folders(&self) -> Result<Vec<RemoteFolder>, Failure> {
        self.client.remote_folders().map_err(say)
    }

    fn sync(&self, folder: &FolderRow, state: Option<&str>) -> Result<Synced, Failure> {
        match self.client.sync_items(&folder.remote_id, state) {
            Ok(batch) => Ok(Synced::Batch(batch)),
            // An expired SyncState leaves the item ids as they were.
            Err(pmail_ews::Error::SyncState) => Ok(Synced::Reset(Restart::SameIds)),
            Err(e) => Err(say(e)),
        }
    }

    fn open(&self, _: &FolderRow, message: &MessageRow) -> Result<Opened, Failure> {
        let opened = self.client.open(&message.remote_id).map_err(say)?;
        Ok(Opened {
            text: crate::text::plain(&opened.html),
            preview: String::new(),
            html: opened.html,
            to: opened.to,
            cc: opened.cc,
            reply_to: opened.reply_to,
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

    fn origin(&self, _: &FolderRow, message: &MessageRow) -> Result<Origin, Failure> {
        self.client.origin(&message.remote_id).map_err(say)
    }

    fn attachment(&self, _: &FolderRow, _: &MessageRow, id: &str) -> Result<Vec<u8>, Failure> {
        self.client.attachment(id).map(|file| file.content).map_err(say)
    }

    fn act(&self, act: &Act, moves: &Moves<'_>, ids: &[String]) -> Result<Vec<String>, Failure> {
        // A move goes to the folder the store chose, so both agree on where the message is.
        let action = match (act, moves.to) {
            (Act::Archive | Act::Trash | Act::ToInbox | Act::ToSent | Act::Move(_), Some(to)) => {
                Action::Move(to.remote_id.clone())
            }
            _ => action(act),
        };
        self.client.act(&action, ids).map_err(say)
    }

    fn send(&self, draft: &Draft, answering: Option<&Answering<'_>>) -> Result<(), Failure> {
        let mut draft = draft.clone();
        draft.answers = draft
            .answers
            .take()
            .and_then(|(_, how)| answering.map(|a| (a.message.remote_id.clone(), how)));
        self.client.send(outgoing(&draft, &self.reply_to)).map_err(say)
    }

    fn watch(&self, timeout: Duration, told: &mut dyn FnMut(Push) -> bool) -> Result<(), Failure> {
        self.client
            .watch(timeout, &mut |what| {
                told(match what {
                    Told::Quiet => Push::Quiet,
                    Told::Folders(ids) => Push::Folders(ids),
                    Told::Restarted => Push::Account,
                })
            })
            .map_err(say)
    }

    fn pushes(&self) -> bool {
        true
    }

    fn calendar(&self) -> bool {
        true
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

    fn folder_new(&self, parent: Option<&FolderRow>, name: &str) -> Result<String, Failure> {
        self.client
            .folder_new(parent.map_or("root", |f| f.remote_id.as_str()), name)
            .map_err(say)
    }

    fn folder_rename(&self, folder: &FolderRow, name: &str) -> Result<(), Failure> {
        self.client.folder_rename(&folder.remote_id, name).map_err(say)
    }

    fn folder_delete(&self, folder: &FolderRow) -> Result<(), Failure> {
        self.client.folder_delete(&folder.remote_id).map_err(say)
    }

    fn folder_uses(&self) -> Result<Vec<FolderUse>, Failure> {
        self.client.folder_uses().map_err(say)
    }

    fn folder_remove_empty(&self, folder: &FolderRow) -> Result<(), Failure> {
        self.client.folder_remove_empty(&folder.remote_id).map_err(say)
    }

    fn contact_phones(&self) -> Result<Vec<ContactPhones>, Failure> {
        self.client.contact_phones().map_err(say)
    }

    fn clean_phones(&self, id: &str) -> Result<Vec<Repeat>, Failure> {
        self.client.clean_phones(id).map_err(say)
    }

    fn filters(&self) -> Result<Vec<Filter>, Failure> {
        self.client.rules().map_err(say)
    }

    fn filter_new(&self, new: &NewFilter) -> Result<String, Failure> {
        self.client.rule_new(new).map_err(say)
    }

    fn filter_delete(&self, id: &str, drop_outlook: bool) -> Result<(), Failure> {
        self.client.rule_delete(id, drop_outlook).map_err(say)
    }

    fn book(&self) -> Option<RemoteBook> {
        Some(RemoteBook {
            name: BOOK.into(),
            url: "contacts".into(),
            writable: false,
        })
    }

    fn sync_contacts(&self, state: Option<&str>, known: &[(String, String)]) -> Result<ContactBatch, Failure> {
        let Some(state) = state else {
            return self.all_contacts(known);
        };
        match self.client.contacts(Some(state)) {
            Err(pmail_ews::Error::SyncState) => self.all_contacts(known),
            other => other.map_err(say),
        }
    }
}

impl Exchange {
    /// Every contact of the Contacts folder, page after page, as one batch. A listing from no state says nothing of
    /// what was deleted, so the `known` contacts no page brought are removed (one changed here is kept by the store).
    fn all_contacts(&self, known: &[(String, String)]) -> Result<ContactBatch, Failure> {
        let mut all = self.client.contacts(None).map_err(say)?;
        while all.more {
            let page = self.client.contacts(Some(&all.state)).map_err(say)?;
            all.changes.extend(page.changes);
            all.state = page.state;
            all.more = page.more;
        }
        let listed: HashSet<&str> = all
            .changes
            .iter()
            .filter_map(|c| match c {
                ContactChange::Upsert(contact) => Some(contact.id.as_str()),
                ContactChange::Remove(_) => None,
            })
            .collect();
        let gone: Vec<ContactChange> = known
            .iter()
            .filter(|(id, _)| !listed.contains(id.as_str()))
            .map(|(id, _)| ContactChange::Remove(id.clone()))
            .collect();
        all.changes.extend(gone);
        Ok(all)
    }
}

/// What `pmail-ews` does for an act.
#[must_use]
pub fn action(act: &Act) -> Action {
    match act {
        Act::Read => Action::Read,
        Act::Unread => Action::Unread,
        Act::Flag => Action::Flag,
        Act::Unflag => Action::Unflag,
        Act::Archive => Action::Archive,
        Act::Trash => Action::Trash,
        Act::Delete => Action::Delete,
        Act::ToInbox => Action::Inbox,
        Act::ToSent => Action::Sent,
        Act::Move(id) => Action::Move(id.clone()),
    }
}

/// The draft `pmail-ews` sends, with the identity's `reply_to`: the plain body becomes HTML.
#[must_use]
pub fn outgoing(draft: &Draft, reply_to: &str) -> client::Draft {
    client::Draft {
        to: draft.to.clone(),
        cc: draft.cc.clone(),
        subject: draft.subject.clone(),
        html: body::from_text(&draft.body),
        reply_to: reply_to.to_owned(),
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
    local_time(at).map(|at| at.with_timezone(&Utc))
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{}/../ews/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    /// A `SyncFolderItems` reply on the Contacts folder: these contacts created, the state it ends at, and whether
    /// more wait.
    fn contacts_page(ids: &[&str], state: &str, more: bool) -> String {
        let created = ids.iter().fold(String::new(), |mut xml, id| {
            let _ = write!(
                xml,
                r#"<t:Create><t:Contact><t:ItemId Id="{id}" ChangeKey="CK"/></t:Contact></t:Create>"#
            );
            xml
        });
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><m:SyncFolderItemsResponse xmlns:m="http://schemas.microsoft.com/exchange/services/2006/messages" xmlns:t="http://schemas.microsoft.com/exchange/services/2006/types"><m:ResponseMessages><m:SyncFolderItemsResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:SyncState>{state}</m:SyncState><m:IncludesLastItemInRange>{}</m:IncludesLastItemInRange><m:Changes>{created}</m:Changes></m:SyncFolderItemsResponseMessage></m:ResponseMessages></m:SyncFolderItemsResponse></s:Body></s:Envelope>"#,
            !more
        )
    }

    fn removed(batch: &ContactBatch) -> Vec<&str> {
        batch
            .changes
            .iter()
            .filter_map(|c| match c {
                ContactChange::Remove(id) => Some(id.as_str()),
                ContactChange::Upsert(_) => None,
            })
            .collect()
    }

    fn known(ids: &[&str]) -> Vec<(String, String)> {
        ids.iter().map(|id| ((*id).to_owned(), "CK".to_owned())).collect()
    }

    #[test]
    fn contacts_listed_again_after_an_expired_state_drop_those_the_server_no_longer_has() {
        let exchange = Exchange::over(Client::with_transport(|soap: &str| {
            if soap.contains("<m:SyncState>C-expired</m:SyncState>") {
                Ok(fixture("sync-invalid-state.xml"))
            } else if soap.contains("<m:SyncFolderItems>") {
                Ok(fixture("contacts-sync.xml"))
            } else if soap.contains("<m:GetItem>") {
                Ok(fixture("contacts-items.xml"))
            } else {
                Err(pmail_ews::Error::Http("unexpected request".into()))
            }
        }));

        let batch = exchange
            .sync_contacts(Some("C-expired"), &known(&["C-ana", "C-left"]))
            .unwrap();

        assert_eq!(removed(&batch), ["C-old", "C-left"]);
    }

    #[test]
    fn a_listing_from_no_state_drops_only_what_no_page_brought() {
        let exchange = Exchange::over(Client::with_transport(|soap: &str| {
            if soap.contains("<m:SyncState>P1</m:SyncState>") {
                Ok(contacts_page(&["C-bia"], "P2", false))
            } else if soap.contains("<m:SyncFolderItems>") {
                Ok(contacts_page(&["C-ana"], "P1", true))
            } else if soap.contains("<m:GetItem>") {
                Ok(fixture("contacts-items.xml"))
            } else {
                Err(pmail_ews::Error::Http("unexpected request".into()))
            }
        }));

        let batch = exchange
            .sync_contacts(None, &known(&["C-ana", "C-bia", "C-left"]))
            .unwrap();

        assert_eq!(
            (removed(&batch), batch.state.as_str(), batch.more),
            (vec!["C-left"], "P2", false)
        );
    }

    #[test]
    fn moving_to_a_folder_names_its_id() {
        assert_eq!(action(&Act::Move("abc".into())), Action::Move("abc".into()));
    }

    #[test]
    fn a_reply_keeps_the_message_it_answers() {
        let draft = Draft {
            to: "a@b.c".into(),
            answers: Some(("m1".into(), Respond::ReplyAll)),
            ..Draft::default()
        };

        assert!(matches!(outgoing(&draft, "").reply, Some((id, soap::Respond::ReplyAll)) if id == "m1"));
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
