//! A message as the helper hands it to the app: the item EWS returned, with its arrival written for the list.

use std::fmt::Display;

use chrono::{DateTime, Datelike, TimeZone, Utc};
use serde::Serialize;

use crate::soap::Item;

/// One message, the JSON `list` prints (field names as the app's `Message` shape writes them).
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mail {
    pub id: String,
    pub from_name: String,
    pub from_address: String,
    pub subject: String,
    pub preview: String,
    pub body: String,
    pub unread: bool,
    pub flagged: bool,
    pub attachment: String,
    pub attachment_size: String,
    pub attachment_id: String,
    pub time: String,
    pub date: String,
    /// `today`, `yesterday` or `earlier`, in the person's time zone.
    pub day: String,
}

impl Mail {
    #[must_use]
    pub fn new<Tz: TimeZone>(item: Item, now: &DateTime<Tz>) -> Self
    where
        Tz::Offset: Display,
    {
        let Stamp { time, date, day } = stamp(&item.received, now);
        Self {
            id: item.id,
            from_name: item.from_name,
            from_address: item.from_address,
            subject: item.subject,
            preview: item.preview,
            body: item.body,
            unread: item.unread,
            flagged: item.flagged,
            attachment: item.attachment,
            attachment_size: item.attachment_size,
            attachment_id: item.attachment_id,
            time,
            date,
            day,
        }
    }
}

/// When a message arrived, in `now`'s zone.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Stamp {
    /// The list's: the hour today and yesterday ("09:42"), else day and month ("01/12").
    pub time: String,
    /// The open message's: "12/12/2026 · 09:42".
    pub date: String,
    pub day: String,
}

/// `received`, an RFC 3339 instant, against `now`. An unreadable instant is `earlier`, with no text.
#[must_use]
pub fn stamp<Tz: TimeZone>(received: &str, now: &DateTime<Tz>) -> Stamp
where
    Tz::Offset: Display,
{
    let Ok(at) = DateTime::parse_from_rfc3339(received) else {
        return Stamp {
            day: "earlier".into(),
            ..Stamp::default()
        };
    };
    let local = at.with_timezone(&Utc).with_timezone(&now.timezone());
    let days = now.date_naive().num_days_from_ce() - local.date_naive().num_days_from_ce();
    // A clock behind the server's makes a new message look as if from tomorrow: it is today's.
    let days = days.max(0);
    let day = match days {
        0 => "today",
        1 => "yesterday",
        _ => "earlier",
    };
    let hour = local.format("%H:%M").to_string();
    Stamp {
        time: if days <= 1 {
            hour.clone()
        } else {
            local.format("%d/%m").to_string()
        },
        date: format!("{} · {hour}", local.format("%d/%m/%Y")),
        day: day.into(),
    }
}

/// A size as the attachment chip writes it: "512 B", "284 KB", "1,5 MB".
#[must_use]
pub fn size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * KB;
    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < MB {
        format!("{} KB", (bytes + KB / 2) / KB)
    } else {
        let tenths = (bytes * 10 + MB / 2) / MB;
        format!("{},{} MB", tenths / 10, tenths % 10)
    }
}

/// The addresses in a recipients line: split at commas and semicolons outside quotes, each `Name <address>` kept
/// as its address. `"Silva, Ana" <ana@x.com>, bia@y.com` is `["ana@x.com", "bia@y.com"]`.
#[must_use]
pub fn addresses(list: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut quoted = false;
    for c in list.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' | ';' if !quoted => parts.push(String::new()),
            _ => parts.last_mut().map_or((), |part| part.push(c)),
        }
    }
    parts
        .iter()
        .map(|part| {
            let part = part.trim();
            part.rsplit_once('<')
                .and_then(|(_, rest)| rest.strip_suffix('>'))
                .unwrap_or(part)
                .trim()
                .to_owned()
        })
        .filter(|a| !a.is_empty())
        .collect()
}
