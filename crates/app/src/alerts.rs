//! The person's alerts for new mail, kept in PMail rather than on the account's server: the service checks each new
//! message, in whatever folder it is, against them, and tells another program of the ones they are for.
//!
//! A message is told once per alert (the store keeps what was told). A delivery that fails is tried again for about an
//! hour; one cut short, by the service's end or its time limit, may have arrived, and is given up rather than
//! repeated. What is told, and why so little, is in [`pmail_core::Notice`].

pub mod consent;
mod programs;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::{DateTime, Local};
use pmail_core::sync::Role;
use pmail_core::{Authentication, Conditions, Notice, Origin, Seen, Subject, Target, clean};
use pmail_store::mail::CLOCK_SLACK;
use pmail_store::{Alert, MessageRow, Outcome, Store};

pub use programs::{Programs, located};

use crate::engine::Engine;
use crate::source::{Failure, say};

/// The pauses before each new try of a delivery that failed, in seconds: about an hour in all.
const RETRIES: [i64; 7] = [30, 60, 120, 300, 600, 900, 1800];

/// The pauses before a message the server did not describe is asked for again, in seconds.
const ASKS: [i64; 3] = [30, 60, 120];

/// How much of a program's or a server's reason is kept.
const REASON: usize = 200;

/// Asks an account's server what a sync does not bring of a message.
pub trait Origins: Send + Sync {
    /// # Errors
    /// The server's refusal, in words.
    fn origin(&self, message: &MessageRow) -> Result<Origin, Failure>;
}

impl Origins for Engine {
    fn origin(&self, message: &MessageRow) -> Result<Origin, Failure> {
        let remote = self
            .remote(message.account_id)
            .ok_or("a conta não está sincronizando")?;
        let folder = self.store().folder(message.folder_id).map_err(say)?;
        remote.origin(&folder, message)
    }
}

/// Why a target was not told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Untold {
    /// It said so, or never ran: worth another try.
    Refused(Failure),
    /// It ran and did not say: it may have been told, and another try might tell it twice.
    Unknown(Failure),
}

/// Tells a target of a message.
pub trait Deliver {
    /// # Errors
    /// Why it was not told.
    fn deliver(&self, target: &Target, notice: &Notice) -> Result<(), Untold>;
}

/// The alerts kept, and the servers that complete what is known of a message.
pub struct Alerts {
    store: Arc<Store>,
    origins: Arc<dyn Origins>,
}

/// What of a message the store may lack: Exchange's sync gives no recipients, nor the address of a sender of its own.
fn seen<'a>(message: &'a MessageRow, to: &'a str) -> Seen<'a> {
    let known = |text: &'a str| Some(text).filter(|t| !t.trim().is_empty());
    Seen {
        from: known(&message.from_address),
        to: known(to),
        subject: &message.subject,
    }
}

fn recipients(to: &str, cc: &str) -> String {
    [to, cc]
        .into_iter()
        .filter(|list| !list.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The sender's address, as the server says it now, else as the sync brought it.
fn address<'a>(message: &'a MessageRow, origin: &'a Origin) -> &'a str {
    if origin.from.is_empty() {
        &message.from_address
    } else {
        &origin.from
    }
}

/// Whether the alert is for the message once the server has said the rest: what it leaves out counts as empty.
fn matches_whole(conditions: &Conditions, message: &MessageRow, origin: &Origin) -> bool {
    let to = recipients(&origin.to, &origin.cc);
    conditions.matches(&Seen {
        from: Some(address(message, origin)),
        to: Some(&to),
        subject: &message.subject,
    }) == Some(true)
}

impl Alerts {
    #[must_use]
    pub fn new(store: Arc<Store>, origins: Arc<dyn Origins>) -> Self {
        Self { store, origins }
    }

    #[must_use]
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Gives up on what the last service left half delivered.
    ///
    /// # Errors
    /// When the store cannot be written.
    pub fn start(&self) -> Result<(), Failure> {
        self.store
            .end_interrupted_deliveries("o PMail foi encerrado durante a entrega, que pode ter chegado")
            .map_err(say)
    }

    /// Whether a message kept is one `conditions` are for, asking the server only when that depends on it.
    ///
    /// # Errors
    /// When the server had to be asked and did not answer.
    pub fn is_for(&self, conditions: &Conditions, message: &MessageRow) -> Result<bool, Failure> {
        match self.known(conditions, message) {
            Some(known) => Ok(known),
            None => self.origins.origin(message).and_then(|origin| {
                Ok(matches_whole(conditions, message, &origin)
                    && !self.sent_by_account(message, address(message, &origin))?)
            }),
        }
    }

    /// Whether the message is the account's own, filed after it was sent. One the person sent to themselves arrives in
    /// the inbox.
    fn sent_by_account(&self, message: &MessageRow, from: &str) -> Result<bool, Failure> {
        let own = self.store.account(message.account_id).map_err(say)?.email;
        Ok(from.eq_ignore_ascii_case(own.trim()) && !self.in_inbox(message)?)
    }

    fn in_inbox(&self, message: &MessageRow) -> Result<bool, Failure> {
        let folder = self.store.folder(message.folder_id).map_err(say)?;
        Ok(folder.role == Some(Role::Inbox))
    }

    /// What the store alone says of [`Alerts::is_for`]; none when the server has to be asked.
    #[must_use]
    pub fn known(&self, conditions: &Conditions, message: &MessageRow) -> Option<bool> {
        let matches = conditions.matches(&seen(message, &recipients(&message.to, &message.cc)));
        if matches != Some(true) {
            return matches;
        }
        // With no address, the sender may be the account itself, which counts only in the inbox.
        let own = self.sent_by_account(message, &message.from_address).ok()?;
        let settled = own || !message.from_address.is_empty() || self.in_inbox(message).ok()?;
        settled.then_some(!own)
    }
}

/// What the service remembers between one pass and the next.
#[derive(Default)]
pub struct Watch {
    /// The messages whose server did not answer: how many times it was asked, and when it is asked again.
    asked: HashMap<i64, (usize, i64)>,
}

impl Watch {
    /// Checks the messages that arrived, then delivers at most one notice, so an update waits for no more than that.
    /// When the next pass is due, if there is something left to do; times are Unix seconds, `clock` what it is now.
    pub fn pass(&mut self, alerts: &Alerts, programs: &dyn Deliver, clock: &dyn Fn() -> i64) -> Option<i64> {
        let now = clock();
        let done = self
            .check(alerts, now)
            .and_then(|()| deliver_next(alerts, programs, clock));
        if let Err(error) = done {
            eprintln!("pmail: the alerts could not be checked: {error}");
            return Some(now + RETRIES[0]);
        }
        let asks = self.asked.values().map(|&(_, at)| at).min();
        asks.into_iter()
            .chain(alerts.store.next_delivery().ok().flatten())
            .min()
    }

    fn check(&mut self, alerts: &Alerts, now: i64) -> Result<(), Failure> {
        let store = &alerts.store;
        let waiting = store.alert_candidates().map_err(say)?;
        let there: HashSet<i64> = waiting.iter().map(|m| m.id).collect();
        self.asked.retain(|id, _| there.contains(id));
        if waiting.is_empty() {
            return Ok(());
        }
        let on: Vec<Alert> = store.alerts().map_err(say)?.into_iter().filter(|a| a.active).collect();
        // An account whose server did not answer is not asked again in this pass.
        let mut away = HashSet::new();
        for message in waiting {
            let candidates: Vec<(&Alert, Option<bool>)> = on
                .iter()
                .filter(|a| a.alert.account_id.is_none_or(|id| id == message.account_id))
                // An older message moved to another folder is new there, not to the person.
                .filter(|a| message.received == 0 || message.received >= a.alert.created - CLOCK_SLACK)
                .map(|a| (a, alerts.known(&a.alert.conditions, &message)))
                .filter(|(_, known)| *known != Some(false))
                .collect();
            if candidates.is_empty() {
                store.settle_alerts(&message, &[], now).map_err(say)?;
                continue;
            }
            let (tries, due) = self.asked.get(&message.id).copied().unwrap_or_default();
            if due > now {
                continue;
            }
            if away.contains(&message.account_id) {
                self.asked.insert(message.id, (tries, now + ASKS[0]));
                continue;
            }
            let origin = alerts.origins.origin(&message);
            if let (Err(_), Some(pause)) = (&origin, ASKS.get(tries)) {
                away.insert(message.account_id);
                self.asked.insert(message.id, (tries + 1, now + pause));
                continue;
            }
            self.asked.remove(&message.id);
            let from = origin
                .as_ref()
                .map_or(message.from_address.as_str(), |o| address(&message, o));
            if alerts.sent_by_account(&message, from)? {
                store.settle_alerts(&message, &[], now).map_err(say)?;
                continue;
            }
            let mut notices = Vec::new();
            for (alert, known) in candidates {
                let is_for = match &origin {
                    Ok(origin) => matches_whole(&alert.alert.conditions, &message, origin),
                    Err(why) => {
                        if known.is_none() {
                            let why = format!(
                                "e-mail {} não conferido em {}: {}",
                                message.id,
                                local(now).format("%d/%m/%Y %H:%M"),
                                clean(why, REASON)
                            );
                            store.set_alert_error(alert.id, &why).map_err(say)?;
                        }
                        known == Some(true)
                    }
                };
                if is_for {
                    let notice = notice(alert.id, store, &message, origin.as_ref().ok(), now);
                    notices.push((alert.id, serde_json::to_string(&notice).map_err(say)?));
                }
            }
            store.settle_alerts(&message, &notices, now).map_err(say)?;
        }
        Ok(())
    }
}

fn local(at: i64) -> DateTime<Local> {
    DateTime::from_timestamp(at, 0)
        .unwrap_or_default()
        .with_timezone(&Local)
}

fn notice(alert: i64, store: &Store, message: &MessageRow, origin: Option<&Origin>, now: i64) -> Notice {
    let account = store.account(message.account_id).map_or_default(|a| a.name);
    let at = if message.received == 0 { now } else { message.received };
    let received = local(at);
    Notice::new(
        alert,
        &Subject {
            id: message.id,
            account: &account,
            from_name: &message.from_name,
            from_address: origin.map_or(message.from_address.as_str(), |o| address(message, o)),
            subject: &message.subject,
        },
        &received,
        origin.map_or_else(Authentication::default, |o| o.authentication.clone()),
    )
}

fn deliver_next(alerts: &Alerts, programs: &dyn Deliver, clock: &dyn Fn() -> i64) -> Result<(), Failure> {
    let store = &alerts.store;
    let Some(delivery) = store.take_delivery(clock()).map_err(say)? else {
        return Ok(());
    };
    let told = serde_json::from_str::<Notice>(&delivery.notice)
        .map_err(|error| Untold::Unknown(error.to_string()))
        .and_then(|notice| programs.deliver(&delivery.target, &notice));
    // Counted from the end of the try, which may have taken a while.
    let now = clock();
    let outcome = match told {
        Ok(()) => Outcome::Delivered,
        Err(Untold::Unknown(why)) => Outcome::Failed(clean(&why, REASON)),
        Err(Untold::Refused(why)) => {
            let why = clean(&why, REASON);
            let tried = usize::try_from(delivery.attempts).unwrap_or(usize::MAX);
            match RETRIES.get(tried.saturating_sub(1)) {
                Some(pause) => Outcome::Retry { at: now + pause, why },
                None => Outcome::Failed(why),
            }
        }
    };
    store.finish_delivery(delivery.id, &outcome, now).map_err(say)
}

#[cfg(test)]
mod tests;
