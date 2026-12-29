//! The Contacts folder as the address book syncs it: `SyncFolderItems` over the distinguished `contacts` folder for
//! what changed since the last state, then `GetItem`, [`BATCH`] at a time, for the changed contacts' fields.
//! Distribution lists are not people: they are skipped.

use std::collections::HashMap;

use chrono::DateTime;
use pmail_core::{Contact, RemoteContact};
use roxmltree::Node;

use crate::Error;
use crate::soap::{self, MESSAGES, Place, TYPES, child, is, text};
use crate::sync::{self, Kind};

/// The most contacts one `GetItem` asks for.
pub const BATCH: usize = 50;

/// What a change in the Contacts folder asks of the sync, before the contact's fields are read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pending {
    /// New or changed: its fields are fetched.
    Fetch(String),
    Remove(String),
}

/// The Contacts folder's changes since `state`, or all its contacts with none, by id.
#[must_use]
pub fn sync_contacts(state: Option<&str>) -> String {
    sync::request(&Place::Known("contacts"), "<t:BaseShape>IdOnly</t:BaseShape>", state)
}

/// The changes a reply to [`sync_contacts`] holds, in order, the new state and whether more wait.
///
/// # Errors
/// As [`sync::read_changes`].
pub fn parse_sync_contacts(xml: &str) -> Result<(Vec<Pending>, String, bool), Error> {
    sync::read_changes(xml, |kind, node| match kind {
        Kind::Create | Kind::Update if is(node, TYPES, "Contact") => sync::item_id(node).map(Pending::Fetch),
        Kind::Delete => sync::item_id(node).map(Pending::Remove),
        _ => None,
    })
}

/// The contacts' fields: every property, the notes as text.
#[must_use]
pub fn get_contacts(ids: &[String]) -> String {
    soap::envelope(&format!(
        "<m:GetItem><m:ItemShape><t:BaseShape>AllProperties</t:BaseShape><t:BodyType>Text</t:BodyType></m:ItemShape><m:ItemIds>{}</m:ItemIds></m:GetItem>",
        soap::item_ids(ids)
    ))
}

/// The contacts a reply to [`get_contacts`] holds, by id; one the server could not read (deleted meanwhile) is
/// left out.
///
/// # Errors
/// [`Error::Server`] for a fault, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_contacts(xml: &str) -> Result<HashMap<String, RemoteContact>, Error> {
    let doc = soap::parse(xml)?;
    soap::fault(&doc)?;
    Ok(doc
        .descendants()
        .filter(|n| is(n, MESSAGES, "GetItemResponseMessage") && n.attribute("ResponseClass") == Some("Success"))
        .flat_map(|m| m.descendants().filter(|n| is(n, TYPES, "Contact")))
        .filter_map(|n| contact(&n))
        .map(|c| (c.id.clone(), c))
        .collect())
}

pub(crate) fn contact(node: &Node) -> Option<RemoteContact> {
    let item = child(node, "ItemId")?;
    let id = item.attribute("Id")?.to_owned();
    let field = |name| child(node, name).map_or_default(|n| text(&n).trim().to_owned());
    // Each kind keyed by its `Entry`s: `EmailAddress1`…, `MobilePhone`…, `Business` and `Home`.
    let entries = |name| -> Vec<(String, Node)> {
        child(node, name).map_or_default(|list| {
            list.children()
                .filter(|n| is(n, TYPES, "Entry"))
                .map(|n| (n.attribute("Key").unwrap_or_default().to_owned(), n))
                .collect()
        })
    };
    let mut emails = entries("EmailAddresses");
    emails.sort_by(|(a, _), (b, _)| a.cmp(b));
    let address = ["Business", "Home"].iter().find_map(|key| {
        entries("PhysicalAddresses")
            .into_iter()
            .find(|(k, _)| k == key)
            .map(|(_, n)| one_line(&n))
            .filter(|line| !line.is_empty())
    });
    let (first, last) = (field("GivenName"), field("Surname"));
    let name = Some(field("DisplayName"))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| [first.as_str(), last.as_str()].join(" ").trim().to_owned());
    // The day as the person's calendar keeps it, where the server gives it; the instant otherwise.
    let birthday = [field("BirthdayLocal"), field("Birthday")]
        .into_iter()
        .find_map(|at| DateTime::parse_from_rfc3339(&at).ok())
        .map_or_default(|at| at.format("%Y-%m-%d").to_string());
    let texts = |list: Vec<(String, Node)>| -> Vec<String> {
        list.into_iter()
            .map(|(_, n)| text(&n).trim().to_owned())
            .filter(|t| !t.is_empty())
            .collect()
    };
    Some(RemoteContact {
        etag: item.attribute("ChangeKey").unwrap_or_default().to_owned(),
        contact: Contact {
            uid: id.clone(),
            name,
            first,
            last,
            nickname: field("Nickname"),
            emails: texts(emails),
            phones: texts(entries("PhoneNumbers")),
            organization: field("CompanyName"),
            title: field("JobTitle"),
            address: address.unwrap_or_default(),
            birthday,
            notes: field("Body").replace("\r\n", "\n"),
        },
        id,
    })
}

/// A postal address's parts on one line: street, city, state, postal code, country.
fn one_line(entry: &Node) -> String {
    ["Street", "City", "State", "PostalCode", "CountryOrRegion"]
        .iter()
        .filter_map(|name| child(entry, name).map(|n| text(&n).trim().to_owned()))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}
