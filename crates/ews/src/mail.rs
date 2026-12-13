//! A message as the helper hands it to the app: the item EWS returned, with its arrival written for the list.

use std::fmt::Display;

use chrono::{DateTime, TimeZone};
pub use pmail_core::mail::{Stamp, addresses, size, stamp};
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
    /// When it arrived, in Unix seconds; 0 when the server's instant does not read.
    pub received: i64,
}

impl Mail {
    #[must_use]
    pub fn new<Tz: TimeZone>(item: Item, now: &DateTime<Tz>) -> Self
    where
        Tz::Offset: Display,
    {
        let Stamp { time, date, day } = stamp(&item.received, now);
        let received = DateTime::parse_from_rfc3339(&item.received).map_or(0, |at| at.timestamp());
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
            received,
        }
    }
}
