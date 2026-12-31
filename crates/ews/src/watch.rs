//! The server's push, as streaming notifications (Exchange 2010 SP1 on): a subscription over the whole mailbox, and
//! a reply the server keeps open, writing one SOAP envelope per event or, with none, one now and then to show it is
//! there. The subscription outlives the reply, so what happens between two replies is told by the next one.

use std::fmt::Write;
use std::time::Duration;

use roxmltree::Node;

use crate::Error;
use crate::soap::{self, MESSAGES, TYPES, is, text};

/// What a wait on the server's push tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Told {
    /// Nothing new: the server showed it is still there.
    Quiet,
    /// Something changed in the folders with these ids.
    Folders(Vec<String>),
    /// The watch began anew, so what came before it was not told.
    Restarted,
}

/// One envelope of a streaming reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// The folders its events name; none when it only shows the connection lives.
    Folders(Vec<String>),
    /// The server no longer knows the subscription.
    Lost,
}

/// The events that say a folder's messages changed.
const EVENTS: [&str; 5] = [
    "NewMailEvent",
    "CreatedEvent",
    "DeletedEvent",
    "ModifiedEvent",
    "MovedEvent",
];

/// The refusals that mean the subscription is gone, not that the server is.
const LOST: [&str; 4] = [
    "ErrorSubscriptionNotFound",
    "ErrorInvalidSubscription",
    "ErrorSubscriptionUnsubscribed",
    "ErrorExpiredSubscription",
];

/// A subscription to every folder of the mailbox.
#[must_use]
pub fn subscribe() -> String {
    let events = EVENTS.iter().fold(String::new(), |mut all, event| {
        let _ = write!(all, "<t:EventType>{event}</t:EventType>");
        all
    });
    soap::envelope(&format!(
        r#"<m:Subscribe><m:StreamingSubscriptionRequest SubscribeToAllFolders="true"><t:EventTypes>{events}</t:EventTypes></m:StreamingSubscriptionRequest></m:Subscribe>"#
    ))
}

/// The id of the subscription a reply to [`subscribe`] made.
///
/// # Errors
/// [`Error::Server`] for a refusal, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_subscribe(xml: &str) -> Result<String, Error> {
    let doc = soap::parse(xml)?;
    soap::single(&doc, "SubscribeResponseMessage")?
        .children()
        .find(|n| is(n, MESSAGES, "SubscriptionId"))
        .map(|n| text(&n))
        .ok_or_else(|| Error::Xml("sem SubscriptionId".into()))
}

/// Asks for the subscription's events over a reply kept open for `open`, in whole minutes from 1 to 30.
#[must_use]
pub fn events(subscription: &str, open: Duration) -> String {
    let minutes = (open.as_secs() / 60).clamp(1, 30);
    soap::envelope(&format!(
        "<m:GetStreamingEvents><m:SubscriptionIds><t:SubscriptionId>{}</t:SubscriptionId></m:SubscriptionIds><m:ConnectionTimeout>{minutes}</m:ConnectionTimeout></m:GetStreamingEvents>",
        soap::escape(subscription)
    ))
}

/// What one envelope of the reply to [`events`] says.
///
/// # Errors
/// [`Error::Server`] for a refusal other than a lost subscription, [`Error::Xml`] for what is no EWS.
pub fn parse_events(xml: &str) -> Result<Part, Error> {
    let doc = soap::parse(xml)?;
    let lost = doc
        .descendants()
        .any(|n| is(&n, MESSAGES, "ResponseCode") && LOST.contains(&text(&n).as_str()));
    if lost {
        return Ok(Part::Lost);
    }
    let message = soap::single(&doc, "GetStreamingEventsResponseMessage")?;
    let mut folders: Vec<String> = Vec::new();
    // A move names both folders; an event about a folder itself names it and its parent.
    let named = message
        .descendants()
        .filter(|n| EVENTS.iter().any(|e| is(n, TYPES, e)))
        .flat_map(|event| event.children().filter(names_folder))
        .filter_map(|n| n.attribute("Id"));
    for id in named {
        if !folders.iter().any(|f| f == id) {
            folders.push(id.to_owned());
        }
    }
    Ok(Part::Folders(folders))
}

fn names_folder(node: &Node) -> bool {
    ["ParentFolderId", "OldParentFolderId", "FolderId", "OldFolderId"]
        .iter()
        .any(|name| is(node, TYPES, name))
}

/// Cuts a reply that arrives in pieces into its envelopes, wherever the pieces end.
#[derive(Debug, Default)]
pub struct Envelopes {
    pending: Vec<u8>,
}

impl Envelopes {
    /// Takes the next piece; the envelopes it completed.
    pub fn push(&mut self, piece: &[u8]) -> Vec<String> {
        const NAME: &[u8] = b"Envelope>";
        self.pending.extend_from_slice(piece);
        let mut done = Vec::new();
        let mut from = 0;
        while let Some(at) = self.pending[from..].windows(NAME.len()).position(|w| w == NAME) {
            let end = from + at + NAME.len();
            // The closing tag, with or without a prefix, not an opening one with no attributes.
            let tag = self.pending[..end].iter().rposition(|b| *b == b'<');
            if tag.is_some_and(|tag| self.pending.get(tag + 1) == Some(&b'/')) {
                let envelope: Vec<u8> = self.pending.drain(..end).collect();
                done.push(String::from_utf8_lossy(&envelope).trim_start().to_owned());
                from = 0;
            } else {
                from = end;
            }
        }
        done
    }
}
