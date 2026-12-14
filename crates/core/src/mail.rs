//! What a mail source writes for the list and the reader, the same for every account: when a message arrived, an
//! attachment's size and the addresses in a recipients line.

use std::fmt::Display;

use chrono::{DateTime, Datelike, TimeZone, Utc};

use crate::Section;

/// When a message arrived, in `now`'s zone.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Stamp {
    /// The list's: the hour today and yesterday ("09:42"), else day and month ("01/12").
    pub time: String,
    /// The open message's: "12/12/2026 · 09:42".
    pub date: String,
    /// The list's section by day: today, yesterday or earlier.
    pub day: Section,
}

/// `received`, an RFC 3339 instant, against `now`. An unreadable instant is [`Section::Earlier`], with no text.
#[must_use]
pub fn stamp<Tz: TimeZone>(received: &str, now: &DateTime<Tz>) -> Stamp
where
    Tz::Offset: Display,
{
    let Ok(at) = DateTime::parse_from_rfc3339(received) else {
        return Stamp::default();
    };
    let local = at.with_timezone(&Utc).with_timezone(&now.timezone());
    let days = now.date_naive().num_days_from_ce() - local.date_naive().num_days_from_ce();
    // A clock behind the server's makes a new message look as if from tomorrow: it is today's.
    let days = days.max(0);
    let day = match days {
        0 => Section::Today,
        1 => Section::Yesterday,
        _ => Section::Earlier,
    };
    let hour = local.format("%H:%M").to_string();
    Stamp {
        time: if days <= 1 {
            hour.clone()
        } else {
            local.format("%d/%m").to_string()
        },
        date: format!("{} · {hour}", local.format("%d/%m/%Y")),
        day,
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
    named(list).into_iter().map(|(_, address)| address).collect()
}

/// The names and addresses in a recipients line, split as [`addresses`] splits it; the name is empty when only an
/// address was written. `"Silva, Ana" <ana@x.com>` is `("Silva, Ana", "ana@x.com")`.
#[must_use]
pub fn named(list: &str) -> Vec<(String, String)> {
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
            match part
                .rsplit_once('<')
                .and_then(|(name, rest)| Some((name, rest.strip_suffix('>')?)))
            {
                Some((name, address)) => (name.trim().replace('"', ""), address.trim().to_owned()),
                None => (String::new(), part.to_owned()),
            }
        })
        .filter(|(_, a)| !a.is_empty())
        .collect()
}

/// One recipient as a recipients line writes it: `Name <address>`, the name quoted when it holds a character that
/// would split or end the line, so [`named`] reads it back; the address alone when there is no name or the name is
/// the address.
#[must_use]
pub fn line(name: &str, address: &str) -> String {
    let (name, address) = (name.trim(), address.trim());
    if name.is_empty() || name == address {
        address.to_owned()
    } else if name.chars().any(|c| "()<>[]:;@\\,.\"".contains(c)) {
        format!("\"{}\" <{address}>", name.replace(['"', '\\'], ""))
    } else {
        format!("{name} <{address}>")
    }
}

/// A one-line preview: invisible characters dropped, runs of whitespace one space. Newsletters pad the text a client
/// previews with zero-width joiners and soft hyphens so it stops at their teaser.
#[must_use]
pub fn tidy(text: &str) -> String {
    let visible: String = text
        .chars()
        .filter(|c| !matches!(c, '\u{ad}' | '\u{34f}' | '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{feff}'))
        .collect();
    visible.split_whitespace().collect::<Vec<_>>().join(" ")
}
