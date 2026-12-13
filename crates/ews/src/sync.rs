//! A folder's changes since the last sync, as Thunderbird's EWS support asks for them: `SyncFolderItems` with an
//! opaque sync state that each batch ends with, at most [`MAX_CHANGES`] changes per call. Unlike Thunderbird, the
//! headers ride in the item shape, so a batch needs no `GetItem`; Exchange leaves out what a sync cannot give (the
//! recipients), which the app fills when the body is opened.

use std::fmt::Write;

use chrono::DateTime;
use pmail_core::sync::{Batch, Change, Header};
use roxmltree::Node;

use crate::Error;
use crate::soap::{self, MESSAGES, Place, TYPES, child, is, text};

/// The most changes one call asks for, Thunderbird's page size.
pub const MAX_CHANGES: u32 = 256;

/// The headers the list shows, read in the sync itself. `item:Preview` and `item:Flag` need Exchange 2013, which the
/// requests name as their schema.
const HEADERS: [&str; 10] = [
    "item:Subject",
    "message:From",
    "message:Sender",
    "item:DateTimeReceived",
    "message:IsRead",
    "item:HasAttachments",
    "item:Size",
    "message:InternetMessageId",
    "item:Flag",
    "item:Preview",
];

/// What a change in a `SyncFolderItems` reply is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Create,
    Update,
    Delete,
    ReadFlagChange,
}

/// The folder's changes since `state`, or all its messages with none, with their headers.
#[must_use]
pub fn sync_items(folder: &Place, state: Option<&str>) -> String {
    let fields = HEADERS.iter().fold(String::new(), |mut all, field| {
        let _ = write!(all, r#"<t:FieldURI FieldURI="{field}"/>"#);
        all
    });
    request(
        folder,
        &format!("<t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties>{fields}</t:AdditionalProperties>"),
        state,
    )
}

/// A `SyncFolderItems` request over `folder` with the item shape's insides `shape`.
pub(crate) fn request(folder: &Place, shape: &str, state: Option<&str>) -> String {
    let state = state.map_or_default(|s| format!("<m:SyncState>{}</m:SyncState>", soap::escape(s)));
    soap::envelope(&format!(
        "<m:SyncFolderItems><m:ItemShape>{shape}</m:ItemShape><m:SyncFolderId>{}</m:SyncFolderId>{state}<m:MaxChangesReturned>{MAX_CHANGES}</m:MaxChangesReturned></m:SyncFolderItems>",
        soap::folder_id(folder)
    ))
}

/// The changes a `SyncFolderItems` reply holds, in its order, each mapped by `map` from its kind and the element
/// under it (the item, the `ItemId` of a deletion, the `ReadFlagChange` itself); the new state; and whether more changes wait.
///
/// # Errors
/// [`Error::SyncState`] when the server no longer takes the state the call resumed from, [`Error::Server`] for
/// another refusal or a fault, [`Error::Xml`] for a reply that is no EWS.
pub(crate) fn read_changes<T>(
    xml: &str,
    mut map: impl FnMut(Kind, &Node) -> Option<T>,
) -> Result<(Vec<T>, String, bool), Error> {
    let doc = soap::parse(xml)?;
    let message = soap::single(&doc, "SyncFolderItemsResponseMessage")?;
    let field = |name| {
        message
            .children()
            .find(|n| is(n, MESSAGES, name))
            .map_or_default(|n| text(&n))
    };
    let changes = message
        .children()
        .filter(|n| is(n, MESSAGES, "Changes"))
        .flat_map(|changes| changes.children().filter(Node::is_element))
        .filter_map(|change| {
            let kind = match change.tag_name().name() {
                "Create" => Kind::Create,
                "Update" => Kind::Update,
                "Delete" => Kind::Delete,
                "ReadFlagChange" => Kind::ReadFlagChange,
                _ => return None,
            };
            let inner = match kind {
                Kind::Create | Kind::Update => change.children().find(Node::is_element),
                Kind::Delete => child(&change, "ItemId"),
                Kind::ReadFlagChange => Some(change),
            }?;
            map(kind, &inner)
        })
        .collect();
    // Exchange says whether this batch reached the last change; an old server that leaves it out has no more.
    Ok((changes, field("SyncState"), field("IncludesLastItemInRange") == "false"))
}

/// The batch a `SyncFolderItems` reply for [`sync_items`] holds.
///
/// # Errors
/// As [`read_changes`].
pub fn parse_sync_items(xml: &str) -> Result<Batch, Error> {
    let (changes, state, more) = read_changes(xml, |kind, node| {
        let id = item_id(node)?;
        Some(match kind {
            Kind::Create | Kind::Update => Change::Upsert(header(node, id)),
            Kind::ReadFlagChange => Change::Flags {
                id,
                unread: child(node, "IsRead").is_some_and(|n| text(&n) == "false"),
                flagged: None,
            },
            Kind::Delete => Change::Remove(id),
        })
    })?;
    Ok(Batch { changes, state, more })
}

/// The `Id` of the node's `ItemId`, or of the node itself when it is one.
pub(crate) fn item_id(node: &Node) -> Option<String> {
    let id = if is(node, TYPES, "ItemId") {
        Some(*node)
    } else {
        child(node, "ItemId")
    };
    id.and_then(|n| n.attribute("Id")).map(str::to_owned)
}

fn header(node: &Node, id: String) -> Header {
    let field = |name| child(node, name).map_or_default(|n| text(&n));
    // A message sent on someone's behalf names them in From; one without From is from its Sender.
    let mailbox = ["From", "Sender"]
        .iter()
        .find_map(|name| child(node, name).and_then(|f| child(&f, "Mailbox")));
    let in_box = |name| mailbox.and_then(|m| child(&m, name)).map_or_default(|n| text(&n));
    let from_address = if in_box("RoutingType") == "EX" {
        String::new()
    } else {
        in_box("EmailAddress")
    };
    let message_id = field("InternetMessageId");
    Header {
        id,
        message_id: message_id
            .trim()
            .trim_start_matches('<')
            .trim_end_matches('>')
            .to_owned(),
        from_name: in_box("Name"),
        from_address,
        subject: field("Subject"),
        preview: pmail_core::mail::tidy(&field("Preview")),
        received: DateTime::parse_from_rfc3339(&field("DateTimeReceived")).map_or(0, |at| at.timestamp()),
        unread: field("IsRead") == "false",
        flagged: child(node, "Flag")
            .and_then(|f| child(&f, "FlagStatus"))
            .is_some_and(|n| text(&n) == "Flagged"),
        has_attachment: field("HasAttachments") == "true",
        size: field("Size").parse().unwrap_or(0),
        ..Header::default()
    }
}
