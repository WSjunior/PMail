//! Google Calendar over its REST API: the events of every calendar the person shows in Google Calendar, and new
//! events in the primary one. An event's id names its calendar, `calendar|event`, so it can be deleted from there.

use std::sync::Arc;

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use serde::Deserialize;
use ureq::Agent;

use crate::Error;
use crate::auth::Auth;
use crate::oauth::encode;

const API: &str = "https://www.googleapis.com/calendar/v3";

/// One event, in the person's local time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    pub title: String,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub location: String,
    pub all_day: bool,
}

/// An event to create, in the person's local time. An all-day one ends at the midnight after its last day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEvent {
    pub title: String,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub location: String,
    pub all_day: bool,
    pub notes: String,
}

#[derive(Deserialize)]
struct Page<T> {
    #[serde(default = "Vec::new")]
    items: Vec<T>,
    #[serde(rename = "nextPageToken")]
    next: Option<String>,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    selected: bool,
}

#[derive(Deserialize)]
struct Item {
    id: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    location: String,
    #[serde(default)]
    status: String,
    start: When,
    end: When,
}

#[derive(Deserialize)]
struct When {
    #[serde(rename = "dateTime")]
    at: Option<String>,
    date: Option<String>,
}

fn json_error(e: &serde_json::Error) -> Error {
    Error::Calendar(format!("resposta inesperada: {e}"))
}

/// The calendars the person shows in Google Calendar, the primary one always.
///
/// # Errors
/// [`Error::Calendar`] when the answer is not a calendar list.
pub fn calendars(json: &str) -> Result<Vec<String>, Error> {
    let page: Page<Entry> = serde_json::from_str(json).map_err(|e| json_error(&e))?;
    Ok(page
        .items
        .into_iter()
        .filter(|c| c.primary || c.selected)
        .map(|c| c.id)
        .collect())
}

/// A calendar's events, in `here`'s time; cancelled ones are left out.
///
/// # Errors
/// [`Error::Calendar`] when the answer is not an event list or a time does not parse.
pub fn events<Tz: TimeZone>(calendar: &str, json: &str, here: &Tz) -> Result<Vec<Event>, Error> {
    let page: Page<Item> = serde_json::from_str(json).map_err(|e| json_error(&e))?;
    page.items
        .into_iter()
        .filter(|item| item.status != "cancelled")
        .map(|item| {
            Ok(Event {
                id: format!("{calendar}|{}", item.id),
                title: if item.summary.is_empty() {
                    "(sem título)".into()
                } else {
                    item.summary
                },
                start: local(&item.start, here)?,
                end: local(&item.end, here)?,
                location: item.location,
                all_day: item.start.at.is_none(),
            })
        })
        .collect()
}

fn local<Tz: TimeZone>(when: &When, here: &Tz) -> Result<NaiveDateTime, Error> {
    let bad = |text: &str| Error::Calendar(format!("data inválida: {text}"));
    match (&when.at, &when.date) {
        (Some(at), _) => DateTime::parse_from_rfc3339(at)
            .map(|at| at.with_timezone(here).naive_local())
            .map_err(|_| bad(at)),
        (None, Some(date)) => NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .map(|d| d.and_time(NaiveTime::MIN))
            .map_err(|_| bad(date)),
        (None, None) => Err(bad("sem início ou fim")),
    }
}

/// An event id's calendar and the event's id there.
#[must_use]
pub fn split_id(id: &str) -> Option<(&str, &str)> {
    id.rsplit_once('|')
}

/// The JSON that creates `event`, its times written with `here`'s offset.
#[must_use]
pub fn body<Tz: TimeZone>(event: &NewEvent, here: &Tz) -> String {
    let when = |at: NaiveDateTime| {
        if event.all_day {
            serde_json::json!({ "date": at.date().format("%Y-%m-%d").to_string() })
        } else {
            let at = here
                .from_local_datetime(&at)
                .earliest()
                .map_or_else(|| at.and_utc().to_rfc3339(), |at| at.fixed_offset().to_rfc3339());
            serde_json::json!({ "dateTime": at })
        }
    };
    let mut json = serde_json::json!({
        "summary": event.title,
        "start": when(event.start),
        "end": when(event.end),
    });
    for (key, value) in [("location", &event.location), ("description", &event.notes)] {
        if !value.is_empty() {
            json[key] = serde_json::Value::String(value.clone());
        }
    }
    json.to_string()
}

/// The account's calendars.
pub struct Calendar {
    auth: Arc<Auth>,
    agent: Agent,
}

type Reply = ureq::http::Response<ureq::Body>;

impl Calendar {
    #[must_use]
    pub fn new(auth: Arc<Auth>) -> Self {
        Self {
            auth,
            agent: crate::http::agent(),
        }
    }

    /// Sends the request `send` makes with the agent and the `Authorization` header; the body of a success.
    fn call(&self, send: impl FnOnce(&ureq::Agent, &str) -> Result<Reply, ureq::Error>) -> Result<String, Error> {
        let bearer = format!("Bearer {}", self.auth.token()?);
        let mut reply = send(&self.agent, &bearer).map_err(|e| Error::Http(e.to_string()))?;
        let status = reply.status().as_u16();
        let text = reply.body_mut().read_to_string().unwrap_or_default();
        match status {
            200..=299 => Ok(text),
            401 => Err(Error::Revoked),
            403 if text.contains("insufficientPermissions") || text.contains("ACCESS_TOKEN_SCOPE_INSUFFICIENT") => {
                Err(Error::Scope("o Google Agenda".into()))
            }
            404 | 410 => Err(Error::NotFound),
            _ => Err(Error::Calendar(format!("HTTP {status}"))),
        }
    }

    /// Every page of a list, joined.
    fn pages<T: for<'de> Deserialize<'de>>(&self, url: &str) -> Result<Vec<String>, Error> {
        let mut texts = Vec::new();
        let mut next: Option<String> = None;
        loop {
            let page_url = next
                .as_ref()
                .map_or_else(|| url.to_owned(), |token| format!("{url}&pageToken={}", encode(token)));
            let text = self.call(|agent, bearer| agent.get(&page_url).header("Authorization", bearer).call())?;
            let page: Page<T> = serde_json::from_str(&text).map_err(|e| json_error(&e))?;
            texts.push(text);
            match page.next {
                Some(token) => next = Some(token),
                None => return Ok(texts),
            }
        }
    }

    /// The events of every shown calendar that overlap `[from, to)`, in `here`'s time, by start.
    ///
    /// # Errors
    /// Why Google could not answer.
    pub fn events<Tz: TimeZone>(&self, from: &DateTime<Tz>, to: &DateTime<Tz>, here: &Tz) -> Result<Vec<Event>, Error> {
        let mut all = Vec::new();
        for text in self.pages::<Entry>(&format!("{API}/users/me/calendarList?minAccessRole=reader"))? {
            for id in calendars(&text)? {
                let url = format!(
                    "{API}/calendars/{}/events?singleEvents=true&orderBy=startTime&maxResults=250&timeMin={}&timeMax={}",
                    encode(&id),
                    encode(&from.to_rfc3339()),
                    encode(&to.to_rfc3339()),
                );
                for text in self.pages::<Item>(&url)? {
                    all.extend(events(&id, &text, here)?);
                }
            }
        }
        all.sort_by_key(|e| e.start);
        Ok(all)
    }

    /// Creates `event` in the primary calendar; its id.
    ///
    /// # Errors
    /// Why Google refused it.
    pub fn create<Tz: TimeZone>(&self, event: &NewEvent, here: &Tz) -> Result<String, Error> {
        #[derive(Deserialize)]
        struct Created {
            id: String,
        }
        let sent = body(event, here);
        let text = self.call(|agent, bearer| {
            agent
                .post(format!("{API}/calendars/primary/events"))
                .header("Authorization", bearer)
                .header("Content-Type", "application/json")
                .send(&sent)
        })?;
        let created: Created = serde_json::from_str(&text).map_err(|e| json_error(&e))?;
        Ok(format!("primary|{}", created.id))
    }

    /// Deletes an event by its id.
    ///
    /// # Errors
    /// Why Google refused it.
    pub fn delete(&self, id: &str) -> Result<(), Error> {
        let (calendar, event) = split_id(id).ok_or(Error::NotFound)?;
        let url = format!("{API}/calendars/{}/events/{}", encode(calendar), encode(event));
        self.call(|agent, bearer| agent.delete(&url).header("Authorization", bearer).call())
            .map(|_| ())
    }
}
