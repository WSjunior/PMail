//! The EWS SOAP the helper sends (Exchange 2013 schema, which Exchange 2016 and later answer) and what it reads
//! back: `FindItem` for a folder's ids, `GetItem` for their text, `CreateItem` to send, reply and forward,
//! `UpdateItem` to mark read or flag, `MoveItem` to archive or delete, `FindFolder` for the Archive; and the
//! calendar's: `FindItem` over a `CalendarView`, `CreateItem` and `DeleteItem` for an event.

use std::fmt::Write;
use std::time::Duration;

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use chrono::{DateTime, SecondsFormat, Utc};
use roxmltree::{Document, Node};
use serde::Serialize;

pub(crate) use pmail_core::html::escape;

use crate::{Error, mail};

/// The most characters of a body the helper hands over; a longer one ends in "…".
pub const BODY_LIMIT: usize = 20_000;

/// How much of the body stands in for a preview the server left empty.
const PREVIEW_FROM_BODY: usize = 300;

pub(crate) const TYPES: &str = "http://schemas.microsoft.com/exchange/services/2006/types";
pub(crate) const MESSAGES: &str = "http://schemas.microsoft.com/exchange/services/2006/messages";
const SOAP: &str = "http://schemas.xmlsoap.org/soap/envelope/";

/// A message to send. The body is HTML, as the compose editor writes it.
#[derive(Debug, Clone, Default)]
pub struct Outgoing {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub html: String,
    /// Where answers go instead of the sender (the identity's "Responder para"); empty for none.
    pub reply_to: Vec<String>,
    /// The message this one answers or forwards, which keeps it in that conversation.
    pub reference: Option<Reference>,
}

/// The message a reply or forward answers, at its current version: Exchange refuses a stale or missing change key.
#[derive(Debug, Clone)]
pub struct Reference {
    pub respond: Respond,
    pub id: String,
    pub change_key: String,
}

/// How a message answers the one it references.
#[derive(Debug, Clone, Copy)]
pub enum Respond {
    Reply,
    ReplyAll,
    Forward,
}

/// A folder: one Exchange names (`inbox`, `sentitems`, `deleteditems`) or one found by its id.
#[derive(Debug, Clone, Copy)]
pub enum Place<'a> {
    Known(&'a str),
    Id(&'a str),
}

/// A change to messages' state.
#[derive(Debug, Clone, Copy)]
pub enum Change {
    Read(bool),
    Flag(bool),
}

/// A folder as `FindFolder` answered it.
#[derive(Debug, Clone, Default)]
pub struct Folder {
    pub id: String,
    pub parent: String,
    pub name: String,
    /// `IPF.Note` for mail; a calendar or contacts folder has its own.
    pub class: String,
    pub unread: u32,
    pub total: u32,
}

/// One page of a folder's ids, and whether older ones are left.
#[derive(Debug, Clone, Default)]
pub struct Page {
    pub ids: Vec<String>,
    pub more: bool,
}

/// One message as `GetItem` returned it.
#[derive(Debug, Clone, Default)]
pub struct Item {
    pub id: String,
    pub from_name: String,
    /// The SMTP address; empty for an Exchange-internal (`EX`) one, which means nothing to the person.
    pub from_address: String,
    pub subject: String,
    pub preview: String,
    pub body: String,
    /// RFC 3339, as the server wrote it.
    pub received: String,
    pub unread: bool,
    pub flagged: bool,
    /// The first recipient, whom the Sent folder lists.
    pub to_name: String,
    pub to_address: String,
    /// The first file attachment's name and size, or empty.
    pub attachment: String,
    pub attachment_size: String,
    /// What `GetAttachment` fetches that attachment by, or empty.
    pub attachment_id: String,
}

/// A message's HTML body and the attachments it shows inline by `cid:`.
#[derive(Debug, Clone, Default)]
pub struct Body {
    pub html: String,
    /// The inline pictures' attachment ids, for [`get_attachments`].
    pub inline: Vec<String>,
}

/// An inline picture, as `GetAttachment` answers it.
pub use pmail_core::html::Picture;

/// One calendar event as `FindItem` over a calendar view answered it. A recurring meeting is one event per
/// occurrence in the range, each with its own id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: String,
    pub change_key: String,
    pub subject: String,
    /// The instant it starts, as the server wrote it: RFC 3339 in UTC (`2026-12-14T13:00:00Z`).
    pub start: String,
    pub end: String,
    pub location: String,
    pub all_day: bool,
    /// The organiser's name, else the address.
    pub organizer: String,
}

/// An event to save in the calendar, with no attendees: nobody is invited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEvent {
    pub subject: String,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub location: String,
    /// An all-day event spans whole days: `start` and `end` are midnights, `end` the one after its last day.
    pub all_day: bool,
    /// Plain text.
    pub body: String,
}

/// The folder's newest `limit` item ids.
#[must_use]
pub fn find(folder: &Place, limit: u32) -> String {
    envelope(&format!(
        r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape></m:ItemShape><m:IndexedPageItemView MaxEntriesReturned="{limit}" Offset="0" BasePoint="Beginning"/><m:SortOrder><t:FieldOrder Order="Descending"><t:FieldURI FieldURI="item:DateTimeReceived"/></t:FieldOrder></m:SortOrder><m:ParentFolderIds>{}</m:ParentFolderIds></m:FindItem>"#,
        folder_id(folder)
    ))
}

/// The ids `FindItem` answered, in its order.
///
/// # Errors
/// [`Error::Server`] for a fault or a refused request, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_find(xml: &str) -> Result<Page, Error> {
    let doc = parse(xml)?;
    let message = single(&doc, "FindItemResponseMessage")?;
    Ok(Page {
        ids: message
            .descendants()
            .filter(|n| is(n, TYPES, "ItemId"))
            .filter_map(|n| n.attribute("Id"))
            .map(str::to_owned)
            .collect(),
        // Exchange says whether this page reached the folder's oldest item.
        more: message
            .descendants()
            .find(|n| is(n, MESSAGES, "RootFolder"))
            .and_then(|n| n.attribute("IncludesLastItemInRange"))
            == Some("false"),
    })
}

/// Each item's sender, subject, text body, flags and attachments.
#[must_use]
pub fn get_items(ids: &[String]) -> String {
    let ids = item_ids(ids);
    envelope(&format!(
        r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:BodyType>Text</t:BodyType><t:AdditionalProperties><t:FieldURI FieldURI="item:Subject"/><t:FieldURI FieldURI="item:Body"/><t:FieldURI FieldURI="item:Attachments"/><t:FieldURI FieldURI="item:DateTimeReceived"/><t:FieldURI FieldURI="item:HasAttachments"/><t:FieldURI FieldURI="message:From"/><t:FieldURI FieldURI="message:IsRead"/><t:FieldURI FieldURI="item:Flag"/><t:FieldURI FieldURI="message:ToRecipients"/><t:FieldURI FieldURI="item:Preview"/></t:AdditionalProperties></m:ItemShape><m:ItemIds>{ids}</m:ItemIds></m:GetItem>"#
    ))
}

/// The items `GetItem` answered; one the server could not read (deleted meanwhile) is left out.
///
/// # Errors
/// [`Error::Server`] for a fault, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_items(xml: &str) -> Result<Vec<Item>, Error> {
    let doc = parse(xml)?;
    fault(&doc)?;
    Ok(doc
        .descendants()
        .filter(|n| is(n, MESSAGES, "GetItemResponseMessage") && n.attribute("ResponseClass") == Some("Success"))
        // Each item under `Items`, whatever its kind: a Message, a MeetingRequest, a delivery Report.
        .flat_map(|m| {
            m.children()
                .filter(|n| is(n, MESSAGES, "Items"))
                .flat_map(|items| items.children())
        })
        .filter(Node::is_element)
        .map(|n| item(&n))
        .collect())
}

fn item(node: &Node) -> Item {
    let mailbox = child(node, "From").and_then(|from| child(&from, "Mailbox"));
    let recipient = child(node, "ToRecipients").and_then(|to| child(&to, "Mailbox"));
    let field = |parent: Option<Node>, name| parent.and_then(|p| child(&p, name)).map_or_default(|n| text(&n));
    let routing = field(mailbox, "RoutingType");
    // A signature's logo is an inline picture, not something the person was sent.
    let attachment = child(node, "Attachments").and_then(|a| {
        a.children()
            .find(|n| is(n, TYPES, "FileAttachment") && child(n, "IsInline").is_none_or(|i| text(&i) != "true"))
    });
    let body = clip(field(Some(*node), "Body").replace("\r\n", "\n").trim());
    let preview = Some(pmail_core::mail::tidy(&field(Some(*node), "Preview")))
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| pmail_core::mail::tidy(&body.chars().take(PREVIEW_FROM_BODY).collect::<String>()));
    Item {
        id: child(node, "ItemId")
            .and_then(|n| n.attribute("Id"))
            .unwrap_or_default()
            .to_owned(),
        from_name: field(mailbox, "Name"),
        from_address: if routing == "EX" {
            String::new()
        } else {
            field(mailbox, "EmailAddress")
        },
        subject: field(Some(*node), "Subject"),
        preview,
        body,
        received: field(Some(*node), "DateTimeReceived"),
        unread: field(Some(*node), "IsRead") == "false",
        flagged: field(child(node, "Flag"), "FlagStatus") == "Flagged",
        to_name: field(recipient, "Name"),
        to_address: field(recipient, "EmailAddress"),
        attachment: field(attachment, "Name"),
        attachment_size: field(attachment, "Size").parse().map_or_default(mail::size),
        attachment_id: attachment
            .and_then(|a| child(&a, "AttachmentId"))
            .and_then(|n| n.attribute("Id"))
            .unwrap_or_default()
            .to_owned(),
    }
}

/// The message's body as HTML, with its attachments' descriptions.
#[must_use]
pub fn get_body(id: &str) -> String {
    envelope(&format!(
        r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:BodyType>HTML</t:BodyType><t:AdditionalProperties><t:FieldURI FieldURI="item:Body"/><t:FieldURI FieldURI="item:Attachments"/></t:AdditionalProperties></m:ItemShape><m:ItemIds>{}</m:ItemIds></m:GetItem>"#,
        item_ids(&[id.to_owned()])
    ))
}

/// The body `GetItem` answered and which of its attachments are inline pictures.
///
/// # Errors
/// [`Error::Server`] for a fault or a refused request, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_body(xml: &str) -> Result<Body, Error> {
    let doc = parse(xml)?;
    Ok(body(&first_item(&doc)?))
}

/// The one item a `GetItem` for one id answered.
pub(crate) fn first_item<'a>(doc: &'a Document) -> Result<Node<'a, 'a>, Error> {
    let message = single(doc, "GetItemResponseMessage")?;
    message
        .children()
        .filter(|n| is(n, MESSAGES, "Items"))
        .flat_map(|items| items.children())
        .find(Node::is_element)
        .ok_or_else(|| Error::Xml("sem item".into()))
}

/// The item's body and which of its attachments are inline pictures.
pub(crate) fn body(item: &Node) -> Body {
    // A picture the body shows by `cid:`; a file the person was sent is listed by the reading pane instead.
    let inline = child(item, "Attachments")
        .into_iter()
        .flat_map(|a| a.children())
        .filter(|n| is(n, TYPES, "FileAttachment"))
        .filter(|n| child(n, "ContentId").is_some_and(|c| !text(&c).is_empty()))
        .filter(|n| child(n, "ContentType").is_some_and(|c| text(&c).starts_with("image/")))
        .filter_map(|n| {
            child(&n, "AttachmentId")
                .and_then(|a| a.attribute("Id"))
                .map(str::to_owned)
        })
        .collect();
    Body {
        html: child(item, "Body").map_or_default(|n| text(&n)),
        inline,
    }
}

/// The attachments' contents.
#[must_use]
pub fn get_attachments(ids: &[String]) -> String {
    let ids = ids.iter().fold(String::new(), |mut all, id| {
        let _ = write!(all, r#"<t:AttachmentId Id="{}"/>"#, escape(id));
        all
    });
    envelope(&format!(
        r"<m:GetAttachment><m:AttachmentIds>{ids}</m:AttachmentIds></m:GetAttachment>"
    ))
}

/// The pictures `GetAttachment` answered.
///
/// # Errors
/// [`Error::Server`] for a fault or a refused request, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_attachments(xml: &str) -> Result<Vec<Picture>, Error> {
    let doc = parse(xml)?;
    fault(&doc)?;
    Ok(doc
        .descendants()
        .filter(|n| is(n, MESSAGES, "GetAttachmentResponseMessage") && n.attribute("ResponseClass") == Some("Success"))
        .flat_map(|m| m.descendants())
        .filter(|n| is(n, TYPES, "FileAttachment"))
        .map(|n| {
            let field = |name| child(&n, name).map_or_default(|c| text(&c));
            Picture {
                content_id: field("ContentId"),
                content_type: field("ContentType"),
                content: field("Content"),
            }
        })
        .collect())
}

/// An attachment's file, as `GetAttachment` answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub name: String,
    pub content: Vec<u8>,
}

/// The first file `GetAttachment` answered.
///
/// # Errors
/// [`Error::Server`] for a fault, a refused request or no file, [`Error::Xml`] for a reply that is no EWS or content
/// that is not base64.
pub fn parse_file(xml: &str) -> Result<File, Error> {
    let doc = parse(xml)?;
    fault(&doc)?;
    let file = doc
        .descendants()
        .filter(|n| is(n, MESSAGES, "GetAttachmentResponseMessage") && n.attribute("ResponseClass") == Some("Success"))
        .flat_map(|m| m.descendants())
        .find(|n| is(n, TYPES, "FileAttachment"))
        .ok_or_else(|| Error::Server("o anexo não veio na resposta".into()))?;
    let field = |name| child(&file, name).map_or_default(|c| text(&c));
    let content = BASE64_STANDARD
        .decode(field("Content").trim())
        .map_err(|e| Error::Xml(format!("conteúdo do anexo: {e}")))?;
    Ok(File {
        name: field("Name"),
        content,
    })
}

/// Sends the message and keeps it in Sent Items.
#[must_use]
pub fn send(message: &Outgoing) -> String {
    let recipients = |tag: &str, list: &[String]| {
        if list.is_empty() {
            return String::new();
        }
        let boxes = list.iter().fold(String::new(), |mut all, a| {
            let _ = write!(
                all,
                "<t:Mailbox><t:EmailAddress>{}</t:EmailAddress></t:Mailbox>",
                escape(a)
            );
            all
        });
        format!("<t:{tag}>{boxes}</t:{tag}>")
    };
    let (subject, to, cc) = (
        escape(&message.subject),
        recipients("ToRecipients", &message.to),
        recipients("CcRecipients", &message.cc),
    );
    let html = escape(&message.html);
    let reply_to = recipients("ReplyTo", &message.reply_to);
    // A reply or forward is a response object: Exchange quotes the original (a forward also carries its
    // attachments) below the new text and files it in the original's conversation. Its schema has no `ReplyTo`.
    let item = match &message.reference {
        None => format!(
            r#"<t:Message><t:Subject>{subject}</t:Subject><t:Body BodyType="HTML">{html}</t:Body>{to}{cc}{reply_to}</t:Message>"#
        ),
        Some(reference) => {
            let tag = match reference.respond {
                Respond::Reply => "ReplyToItem",
                Respond::ReplyAll => "ReplyAllToItem",
                Respond::Forward => "ForwardItem",
            };
            format!(
                r#"<t:{tag}><t:Subject>{subject}</t:Subject>{to}{cc}<t:ReferenceItemId Id="{}" ChangeKey="{}"/><t:NewBodyContent BodyType="HTML">{html}</t:NewBodyContent></t:{tag}>"#,
                escape(&reference.id),
                escape(&reference.change_key)
            )
        }
    };
    envelope(&format!(
        r#"<m:CreateItem MessageDisposition="SendAndSaveCopy"><m:SavedItemFolderId><t:DistinguishedFolderId Id="sentitems"/></m:SavedItemFolderId><m:Items>{item}</m:Items></m:CreateItem>"#
    ))
}

/// Whether `CreateItem` sent the message.
///
/// # Errors
/// [`Error::Server`] with the server's reason when it refused.
pub fn parse_created(xml: &str) -> Result<(), Error> {
    let doc = parse(xml)?;
    single(&doc, "CreateItemResponseMessage").map(|_| ())
}

/// The message's current change key, which a reply or forward names.
#[must_use]
pub fn change_key(id: &str) -> String {
    envelope(&format!(
        r"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape></m:ItemShape><m:ItemIds>{}</m:ItemIds></m:GetItem>",
        item_ids(&[id.to_owned()])
    ))
}

/// The change key `GetItem` answered for the first item.
///
/// # Errors
/// [`Error::Server`] when the message is gone or the request refused, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_change_key(xml: &str) -> Result<String, Error> {
    let doc = parse(xml)?;
    let message = single(&doc, "GetItemResponseMessage")?;
    message
        .descendants()
        .find(|n| is(n, TYPES, "ItemId"))
        .and_then(|n| n.attribute("ChangeKey"))
        .map(str::to_owned)
        .ok_or_else(|| Error::Xml("sem ChangeKey".into()))
}

/// Every folder under the mailbox's top one, with its parent, class, unread and total counts.
#[must_use]
pub fn folders() -> String {
    envelope(
        r#"<m:FindFolder Traversal="Deep"><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties><t:FieldURI FieldURI="folder:DisplayName"/><t:FieldURI FieldURI="folder:ParentFolderId"/><t:FieldURI FieldURI="folder:FolderClass"/><t:FieldURI FieldURI="folder:UnreadCount"/><t:FieldURI FieldURI="folder:TotalCount"/></t:AdditionalProperties></m:FolderShape><m:ParentFolderIds><t:DistinguishedFolderId Id="msgfolderroot"/></m:ParentFolderIds></m:FindFolder>"#,
    )
}

/// The folders `FindFolder` answered, whatever their kind.
///
/// # Errors
/// [`Error::Server`] for a fault or a refused request, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_folders(xml: &str) -> Result<Vec<Folder>, Error> {
    let doc = parse(xml)?;
    let message = single(&doc, "FindFolderResponseMessage")?;
    let id = |node: &Node, name| {
        child(node, name)
            .and_then(|n| n.attribute("Id"))
            .unwrap_or_default()
            .to_owned()
    };
    let field = |node: &Node, name| child(node, name).map_or_default(|n| text(&n));
    Ok(message
        .descendants()
        .filter(|n| is(n, TYPES, "Folders"))
        .flat_map(|folders| folders.children().filter(Node::is_element))
        .map(|f| Folder {
            id: id(&f, "FolderId"),
            parent: id(&f, "ParentFolderId"),
            name: field(&f, "DisplayName"),
            class: field(&f, "FolderClass"),
            unread: field(&f, "UnreadCount").parse().unwrap_or(0),
            total: field(&f, "TotalCount").parse().unwrap_or(0),
        })
        .collect())
}

/// The ids of the folders Exchange names (`inbox`, `sentitems`…), which the sidebar has its own rows for.
#[must_use]
pub fn known_folders(names: &[&str]) -> String {
    let ids = names.iter().fold(String::new(), |mut all, name| {
        let _ = write!(all, "{}", folder_id(&Place::Known(name)));
        all
    });
    envelope(&format!(
        r"<m:GetFolder><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape></m:FolderShape><m:FolderIds>{ids}</m:FolderIds></m:GetFolder>"
    ))
}

/// The ids `GetFolder` found; a folder the mailbox lacks is left out.
///
/// # Errors
/// [`Error::Server`] for a fault, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_known(xml: &str) -> Result<Vec<String>, Error> {
    Ok(parse_known_each(xml)?.into_iter().flatten().collect())
}

/// The id `GetFolder` found for each folder asked, in the order asked; none for a folder the mailbox lacks.
///
/// # Errors
/// [`Error::Server`] for a fault, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_known_each(xml: &str) -> Result<Vec<Option<String>>, Error> {
    let doc = parse(xml)?;
    fault(&doc)?;
    Ok(doc
        .descendants()
        .filter(|n| is(n, MESSAGES, "GetFolderResponseMessage"))
        .map(|m| {
            (m.attribute("ResponseClass") == Some("Success"))
                .then(|| m.descendants().find(|n| is(n, TYPES, "FolderId")))
                .flatten()
                .and_then(|n| n.attribute("Id"))
                .map(str::to_owned)
        })
        .collect())
}

/// The top folder named `name`, such as the Archive Outlook keeps beside the inbox.
#[must_use]
pub fn find_folder(name: &str) -> String {
    envelope(&format!(
        r#"<m:FindFolder Traversal="Shallow"><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties><t:FieldURI FieldURI="folder:DisplayName"/></t:AdditionalProperties></m:FolderShape><m:Restriction><t:IsEqualTo><t:FieldURI FieldURI="folder:DisplayName"/><t:FieldURIOrConstant><t:Constant Value="{}"/></t:FieldURIOrConstant></t:IsEqualTo></m:Restriction><m:ParentFolderIds><t:DistinguishedFolderId Id="msgfolderroot"/></m:ParentFolderIds></m:FindFolder>"#,
        escape(name)
    ))
}

/// The id of the folder `FindFolder` found, if any.
///
/// # Errors
/// [`Error::Server`] for a fault or a refused request, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_folder(xml: &str) -> Result<Option<String>, Error> {
    let doc = parse(xml)?;
    let message = single(&doc, "FindFolderResponseMessage")?;
    Ok(message
        .descendants()
        .find(|n| is(n, TYPES, "FolderId"))
        .and_then(|n| n.attribute("Id"))
        .map(str::to_owned))
}

/// Sets one field on each message.
#[must_use]
pub fn update(ids: &[String], change: Change) -> String {
    let (uri, value) = match change {
        Change::Read(read) => ("message:IsRead", format!("<t:IsRead>{read}</t:IsRead>")),
        Change::Flag(on) => (
            "item:Flag",
            format!(
                "<t:Flag><t:FlagStatus>{}</t:FlagStatus></t:Flag>",
                if on { "Flagged" } else { "NotFlagged" }
            ),
        ),
    };
    let changes = ids.iter().fold(String::new(), |mut all, id| {
        let _ = write!(
            all,
            r#"<t:ItemChange><t:ItemId Id="{}"/><t:Updates><t:SetItemField><t:FieldURI FieldURI="{uri}"/><t:Message>{value}</t:Message></t:SetItemField></t:Updates></t:ItemChange>"#,
            escape(id)
        );
        all
    });
    // A meeting request answers to the same change; SendToNone keeps Exchange from writing to its organiser.
    envelope(&format!(
        r#"<m:UpdateItem MessageDisposition="SaveOnly" ConflictResolution="AlwaysOverwrite" SendMeetingInvitationsOrCancellations="SendToNone"><m:ItemChanges>{changes}</m:ItemChanges></m:UpdateItem>"#
    ))
}

/// Moves the messages to another folder.
#[must_use]
pub fn move_items(ids: &[String], to: &Place) -> String {
    envelope(&format!(
        r"<m:MoveItem><m:ToFolderId>{}</m:ToFolderId><m:ItemIds>{}</m:ItemIds></m:MoveItem>",
        folder_id(to),
        item_ids(ids)
    ))
}

/// Deletes the messages at once, without Deleted Items: Thunderbird's "Remover imediatamente".
#[must_use]
pub fn delete_items(ids: &[String]) -> String {
    envelope(&format!(
        r#"<m:DeleteItem DeleteType="HardDelete"><m:ItemIds>{}</m:ItemIds></m:DeleteItem>"#,
        item_ids(ids)
    ))
}

/// Creates a mail folder named `name` under `parent`.
#[must_use]
pub fn create_folder(parent: &Place, name: &str) -> String {
    envelope(&format!(
        r"<m:CreateFolder><m:ParentFolderId>{}</m:ParentFolderId><m:Folders><t:Folder><t:FolderClass>IPF.Note</t:FolderClass><t:DisplayName>{}</t:DisplayName></t:Folder></m:Folders></m:CreateFolder>",
        folder_id(parent),
        escape(name)
    ))
}

/// The id of the folder `CreateFolder` made.
///
/// # Errors
/// [`Error::Server`] with the reason the server refused it, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_created_folder(xml: &str) -> Result<String, Error> {
    let doc = parse(xml)?;
    let message = single(&doc, "CreateFolderResponseMessage")?;
    message
        .descendants()
        .find(|n| is(n, TYPES, "FolderId"))
        .and_then(|n| n.attribute("Id"))
        .map(str::to_owned)
        .ok_or_else(|| Error::Xml("sem FolderId".into()))
}

/// Renames the folder.
#[must_use]
pub fn rename_folder(id: &str, name: &str) -> String {
    envelope(&format!(
        r#"<m:UpdateFolder><m:FolderChanges><t:FolderChange>{}<t:Updates><t:SetFolderField><t:FieldURI FieldURI="folder:DisplayName"/><t:Folder><t:DisplayName>{}</t:DisplayName></t:Folder></t:SetFolderField></t:Updates></t:FolderChange></m:FolderChanges></m:UpdateFolder>"#,
        folder_id(&Place::Id(id)),
        escape(name)
    ))
}

/// Moves the folder, with its messages and subfolders, to Deleted Items.
#[must_use]
pub fn delete_folder(id: &str) -> String {
    envelope(&format!(
        r#"<m:DeleteFolder DeleteType="MoveToDeletedItems"><m:FolderIds>{}</m:FolderIds></m:DeleteFolder>"#,
        folder_id(&Place::Id(id))
    ))
}

/// The calendar's events that overlap `start..end`, recurring ones expanded into their occurrences.
#[must_use]
pub fn calendar(start: &DateTime<Utc>, end: &DateTime<Utc>) -> String {
    envelope(&format!(
        r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties><t:FieldURI FieldURI="item:Subject"/><t:FieldURI FieldURI="calendar:Start"/><t:FieldURI FieldURI="calendar:End"/><t:FieldURI FieldURI="calendar:Location"/><t:FieldURI FieldURI="calendar:IsAllDayEvent"/><t:FieldURI FieldURI="calendar:Organizer"/></t:AdditionalProperties></m:ItemShape><m:CalendarView MaxEntriesReturned="500" StartDate="{}" EndDate="{}"/><m:ParentFolderIds><t:DistinguishedFolderId Id="calendar"/></m:ParentFolderIds></m:FindItem>"#,
        instant(start),
        instant(end)
    ))
}

/// The events `FindItem` answered for a calendar view, in its order (by start).
///
/// # Errors
/// [`Error::Server`] for a fault or a refused request, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_calendar(xml: &str) -> Result<Vec<Event>, Error> {
    let doc = parse(xml)?;
    let message = single(&doc, "FindItemResponseMessage")?;
    Ok(message
        .descendants()
        .filter(|n| is(n, TYPES, "Items"))
        .flat_map(|items| items.children().filter(Node::is_element))
        .map(|n| {
            let field = |name| child(&n, name).map_or_default(|c| text(&c));
            let id = child(&n, "ItemId");
            let attribute = |name| id.and_then(|i| i.attribute(name)).unwrap_or_default().to_owned();
            let mailbox = child(&n, "Organizer").and_then(|o| child(&o, "Mailbox"));
            let organizer = |name| mailbox.and_then(|m| child(&m, name)).map_or_default(|c| text(&c));
            Event {
                id: attribute("Id"),
                change_key: attribute("ChangeKey"),
                subject: field("Subject"),
                start: field("Start"),
                end: field("End"),
                location: field("Location"),
                all_day: field("IsAllDayEvent") == "true",
                organizer: Some(organizer("Name"))
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| organizer("EmailAddress")),
            }
        })
        .collect())
}

/// Saves the event in the calendar without inviting anyone.
#[must_use]
pub fn create_event(event: &NewEvent) -> String {
    // The schema's order: the item's fields (Subject, Body), then the calendar's (Start, End, IsAllDayEvent,
    // Location).
    let location = if event.location.is_empty() {
        String::new()
    } else {
        format!("<t:Location>{}</t:Location>", escape(&event.location))
    };
    envelope(&format!(
        r#"<m:CreateItem SendMeetingInvitations="SendToNone"><m:SavedItemFolderId><t:DistinguishedFolderId Id="calendar"/></m:SavedItemFolderId><m:Items><t:CalendarItem><t:Subject>{}</t:Subject><t:Body BodyType="Text">{}</t:Body><t:Start>{}</t:Start><t:End>{}</t:End><t:IsAllDayEvent>{}</t:IsAllDayEvent>{location}</t:CalendarItem></m:Items></m:CreateItem>"#,
        escape(&event.subject),
        escape(&event.body),
        instant(&event.start),
        instant(&event.end),
        event.all_day
    ))
}

/// The id of the event `CreateItem` saved.
///
/// # Errors
/// [`Error::Server`] with the reason the server refused it, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_created_event(xml: &str) -> Result<String, Error> {
    let doc = parse(xml)?;
    let message = single(&doc, "CreateItemResponseMessage")?;
    message
        .descendants()
        .find(|n| is(n, TYPES, "ItemId"))
        .and_then(|n| n.attribute("Id"))
        .map(str::to_owned)
        .ok_or_else(|| Error::Xml("sem ItemId".into()))
}

/// Moves the event to Deleted Items without telling its attendees; [`parse_done`] reads the reply.
#[must_use]
pub fn delete_event(id: &str) -> String {
    envelope(&format!(
        r#"<m:DeleteItem DeleteType="MoveToDeletedItems" SendMeetingCancellations="SendToNone"><m:ItemIds>{}</m:ItemIds></m:DeleteItem>"#,
        item_ids(&[id.to_owned()])
    ))
}

/// Whether the server did each change it answers with a `name` message.
///
/// # Errors
/// [`Error::Server`] with the first refused change's reason, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_done(xml: &str, name: &str) -> Result<(), Error> {
    let doc = parse(xml)?;
    fault(&doc)?;
    let mut answered = doc.descendants().filter(|n| is(n, MESSAGES, name)).peekable();
    if answered.peek().is_none() {
        return Err(Error::Xml(format!("sem {name}")));
    }
    answered
        .find(|m| m.attribute("ResponseClass") != Some("Success"))
        .map_or(Ok(()), |m| Err(refusal(&m)))
}

/// The ids the moved messages have now, in the order they were asked: Exchange gives a moved item a new id, and
/// an old server that leaves it out keeps the one asked.
///
/// # Errors
/// [`Error::Server`] with the reason when the server refused any of them, [`Error::Xml`] for an answer that is not
/// a `MoveItem` response.
pub fn parse_moved(xml: &str, asked: &[String]) -> Result<Vec<String>, Error> {
    let doc = parse(xml)?;
    fault(&doc)?;
    let answers: Vec<Node> = doc
        .descendants()
        .filter(|n| is(n, MESSAGES, "MoveItemResponseMessage"))
        .collect();
    if answers.is_empty() {
        return Err(Error::Xml("sem MoveItemResponseMessage".into()));
    }
    if let Some(refused) = answers.iter().find(|m| m.attribute("ResponseClass") != Some("Success")) {
        return Err(refusal(refused));
    }
    Ok(asked
        .iter()
        .enumerate()
        .map(|(i, old)| {
            answers
                .get(i)
                .and_then(|m| m.descendants().find(|n| is(n, TYPES, "ItemId")))
                .and_then(|n| n.attribute("Id"))
                .map_or_else(|| old.clone(), str::to_owned)
        })
        .collect())
}

/// The longest wait a busy server is granted before the request goes again.
pub const MAX_BACK_OFF: Duration = Duration::from_mins(5);

/// How long a reply that says the server is busy (`ErrorServerBusy`, in a response message or a SOAP fault) asks
/// to wait before asking again, at most [`MAX_BACK_OFF`]; none for any other reply.
#[must_use]
pub fn back_off(xml: &str) -> Option<Duration> {
    // Most replies are not busy ones: skip parsing them.
    if !xml.contains("ErrorServerBusy") {
        return None;
    }
    let doc = Document::parse(xml).ok()?;
    let busy = doc.descendants().any(|n| {
        let name = n.tag_name().name();
        (name == "ResponseCode" || name == "faultcode") && text(&n).ends_with("ErrorServerBusy")
    });
    if !busy {
        return None;
    }
    doc.descendants()
        .find(|n| n.tag_name().name() == "Value" && n.attribute("Name") == Some("BackOffMilliseconds"))
        .and_then(|n| text(&n).trim().parse().ok())
        .map(|ms| Duration::from_millis(ms).min(MAX_BACK_OFF))
}

pub(crate) fn folder_id(folder: &Place) -> String {
    match folder {
        Place::Known(name) => format!(r#"<t:DistinguishedFolderId Id="{}"/>"#, escape(name)),
        Place::Id(id) => format!(r#"<t:FolderId Id="{}"/>"#, escape(id)),
    }
}

pub(crate) fn item_ids(ids: &[String]) -> String {
    ids.iter().fold(String::new(), |mut all, id| {
        let _ = write!(all, r#"<t:ItemId Id="{}"/>"#, escape(id));
        all
    })
}

/// An instant as `xs:dateTime` in UTC, to the second: `2026-12-14T13:00:00Z`.
fn instant(at: &DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub(crate) fn envelope(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?><soap:Envelope xmlns:soap="{SOAP}" xmlns:t="{TYPES}" xmlns:m="{MESSAGES}"><soap:Header><t:RequestServerVersion Version="Exchange2013"/></soap:Header><soap:Body>{body}</soap:Body></soap:Envelope>"#
    )
}

/// A reply with every character XML does not allow turned into U+FFFD. Exchange writes the control characters a
/// message's subject or preview holds as references (`&#x2;`), and one of them would make the whole reply, and so its
/// folder's sync, unreadable.
#[must_use]
pub fn legible(xml: String) -> String {
    let raw = |c: char| !allowed(u32::from(c));
    if !xml.contains("&#") && !xml.contains(raw) {
        return xml;
    }
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml.as_str();
    while let Some(at) = rest.find(|c| c == '&' || raw(c)) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let bad = match reference(rest) {
            Some((code, len)) => (!allowed(code)).then_some(len),
            None if rest.starts_with('&') => None,
            None => rest.chars().next().map(char::len_utf8),
        };
        let taken = bad.unwrap_or(1);
        out.push_str(if bad.is_some() { "\u{fffd}" } else { &rest[..taken] });
        rest = &rest[taken..];
    }
    out.push_str(rest);
    out
}

/// The code and the length of the numeric character reference `text` starts with.
fn reference(text: &str) -> Option<(u32, usize)> {
    let digits = text.strip_prefix("&#")?;
    let end = digits.find(';')?;
    let digits = &digits[..end];
    let code = match digits.strip_prefix('x') {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => digits.parse(),
    };
    Some((code.ok()?, end + 3))
}

/// Whether XML 1.0 allows the character with this code.
const fn allowed(code: u32) -> bool {
    matches!(code, 0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x1_0000..=0x10_FFFF)
}

pub(crate) fn parse(xml: &str) -> Result<Document<'_>, Error> {
    Document::parse(xml).map_err(|e| Error::Xml(e.to_string()))
}

/// The one response message of `name`, or why the server refused the request.
pub(crate) fn single<'a>(doc: &'a Document, name: &str) -> Result<Node<'a, 'a>, Error> {
    fault(doc)?;
    let message = doc
        .descendants()
        .find(|n| is(n, MESSAGES, name))
        .ok_or_else(|| Error::Xml(format!("sem {name}")))?;
    if message.attribute("ResponseClass") == Some("Success") {
        return Ok(message);
    }
    Err(refusal(&message))
}

/// Why the server refused a response message's request.
pub(crate) fn refusal(message: &Node) -> Error {
    let code = message
        .children()
        .find(|n| is(n, MESSAGES, "ResponseCode"))
        .map(|n| text(&n));
    // The refusals a person causes from the app read in its language; the rest keep the server's words.
    match code.as_deref() {
        Some("ErrorInvalidSyncStateData") => return Error::SyncState,
        Some("ErrorFolderExists") => return Error::Server("já existe uma pasta com esse nome".into()),
        Some("ErrorCalendarEndDateIsEarlierThanStartDate") => {
            return Error::Server("o evento termina antes de começar".into());
        }
        _ => {}
    }
    Error::Server(
        message
            .children()
            .find(|n| is(n, MESSAGES, "MessageText"))
            .or_else(|| message.children().find(|n| is(n, MESSAGES, "ResponseCode")))
            .map_or_else(|| "pedido recusado".into(), |n| text(&n)),
    )
}

pub(crate) fn fault(doc: &Document) -> Result<(), Error> {
    match doc.descendants().find(|n| is(n, SOAP, "Fault")) {
        Some(f) => Err(Error::Server(
            f.children()
                .find(|n| n.has_tag_name("faultstring"))
                .map_or_else(|| "SOAP fault".into(), |n| text(&n)),
        )),
        None => Ok(()),
    }
}

pub(crate) fn is(node: &Node, namespace: &str, name: &str) -> bool {
    node.tag_name().namespace() == Some(namespace) && node.tag_name().name() == name
}

pub(crate) fn child<'a>(node: &Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    node.children().find(|n| is(n, TYPES, name))
}

pub(crate) fn text(node: &Node) -> String {
    node.text().unwrap_or_default().to_owned()
}

/// A body cut at [`BODY_LIMIT`] characters, so fifty newsletters stay far below what the app reads from the helper.
fn clip(body: &str) -> String {
    match body.char_indices().nth(BODY_LIMIT) {
        Some((at, _)) => format!("{}…", &body[..at]),
        None => body.to_owned(),
    }
}
