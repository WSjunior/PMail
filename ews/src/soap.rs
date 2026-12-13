//! The EWS SOAP the helper sends (Exchange 2013 schema, which Exchange 2016 and later answer) and what it reads
//! back: `FindItem` for the inbox's ids, `GetItem` for their text, `CreateItem` to send.

use std::fmt::Write;

use roxmltree::{Document, Node};

use crate::{Error, mail};

/// The most characters of a body the helper hands over; a longer one ends in "…".
pub const BODY_LIMIT: usize = 20_000;

/// How much of the body stands in for a preview the server left empty.
const PREVIEW_FROM_BODY: usize = 300;

const TYPES: &str = "http://schemas.microsoft.com/exchange/services/2006/types";
const MESSAGES: &str = "http://schemas.microsoft.com/exchange/services/2006/messages";
const SOAP: &str = "http://schemas.xmlsoap.org/soap/envelope/";

/// A message to send. The body is HTML, as the compose editor writes it.
#[derive(Debug, Clone, Default)]
pub struct Outgoing {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub html: String,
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
    /// The first file attachment's name and size, or empty.
    pub attachment: String,
    pub attachment_size: String,
}

/// The inbox's newest `limit` item ids.
#[must_use]
pub fn find_inbox(limit: u32) -> String {
    envelope(&format!(
        r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape></m:ItemShape><m:IndexedPageItemView MaxEntriesReturned="{limit}" Offset="0" BasePoint="Beginning"/><m:SortOrder><t:FieldOrder Order="Descending"><t:FieldURI FieldURI="item:DateTimeReceived"/></t:FieldOrder></m:SortOrder><m:ParentFolderIds><t:DistinguishedFolderId Id="inbox"/></m:ParentFolderIds></m:FindItem>"#
    ))
}

/// The ids `FindItem` answered, in its order.
///
/// # Errors
/// [`Error::Server`] for a fault or a refused request, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_find(xml: &str) -> Result<Vec<String>, Error> {
    let doc = parse(xml)?;
    let message = single(&doc, "FindItemResponseMessage")?;
    Ok(message
        .descendants()
        .filter(|n| is(n, TYPES, "ItemId"))
        .filter_map(|n| n.attribute("Id"))
        .map(str::to_owned)
        .collect())
}

/// Each item's sender, subject, text body, flags and attachments.
#[must_use]
pub fn get_items(ids: &[String]) -> String {
    let ids = ids.iter().fold(String::new(), |mut all, id| {
        let _ = write!(all, r#"<t:ItemId Id="{}"/>"#, escape(id));
        all
    });
    envelope(&format!(
        r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:BodyType>Text</t:BodyType><t:AdditionalProperties><t:FieldURI FieldURI="item:Subject"/><t:FieldURI FieldURI="item:Body"/><t:FieldURI FieldURI="item:Attachments"/><t:FieldURI FieldURI="item:DateTimeReceived"/><t:FieldURI FieldURI="item:HasAttachments"/><t:FieldURI FieldURI="message:From"/><t:FieldURI FieldURI="message:IsRead"/><t:FieldURI FieldURI="item:Preview"/></t:AdditionalProperties></m:ItemShape><m:ItemIds>{ids}</m:ItemIds></m:GetItem>"#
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
    let field = |parent: Option<Node>, name| parent.and_then(|p| child(&p, name)).map_or_default(|n| text(&n));
    let routing = field(mailbox, "RoutingType");
    // A signature's logo is an inline picture, not something the person was sent.
    let attachment = child(node, "Attachments").and_then(|a| {
        a.children()
            .find(|n| is(n, TYPES, "FileAttachment") && child(n, "IsInline").is_none_or(|i| text(&i) != "true"))
    });
    let body = clip(field(Some(*node), "Body").replace("\r\n", "\n").trim());
    let preview = Some(tidy(&field(Some(*node), "Preview")))
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| tidy(&body.chars().take(PREVIEW_FROM_BODY).collect::<String>()));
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
        attachment: field(attachment, "Name"),
        attachment_size: field(attachment, "Size").parse().map_or_default(mail::size),
    }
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
    envelope(&format!(
        r#"<m:CreateItem MessageDisposition="SendAndSaveCopy"><m:SavedItemFolderId><t:DistinguishedFolderId Id="sentitems"/></m:SavedItemFolderId><m:Items><t:Message><t:Subject>{}</t:Subject><t:Body BodyType="HTML">{}</t:Body>{}{}</t:Message></m:Items></m:CreateItem>"#,
        escape(&message.subject),
        escape(&message.html),
        recipients("ToRecipients", &message.to),
        recipients("CcRecipients", &message.cc),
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

fn envelope(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?><soap:Envelope xmlns:soap="{SOAP}" xmlns:t="{TYPES}" xmlns:m="{MESSAGES}"><soap:Header><t:RequestServerVersion Version="Exchange2013"/></soap:Header><soap:Body>{body}</soap:Body></soap:Envelope>"#
    )
}

fn parse(xml: &str) -> Result<Document<'_>, Error> {
    Document::parse(xml).map_err(|e| Error::Xml(e.to_string()))
}

/// The one response message of `name`, or why the server refused the request.
fn single<'a>(doc: &'a Document, name: &str) -> Result<Node<'a, 'a>, Error> {
    fault(doc)?;
    let message = doc
        .descendants()
        .find(|n| is(n, MESSAGES, name))
        .ok_or_else(|| Error::Xml(format!("sem {name}")))?;
    if message.attribute("ResponseClass") == Some("Success") {
        return Ok(message);
    }
    let reason = message
        .children()
        .find(|n| is(n, MESSAGES, "MessageText"))
        .or_else(|| message.children().find(|n| is(n, MESSAGES, "ResponseCode")))
        .map_or_else(|| "pedido recusado".into(), |n| text(&n));
    Err(Error::Server(reason))
}

fn fault(doc: &Document) -> Result<(), Error> {
    match doc.descendants().find(|n| is(n, SOAP, "Fault")) {
        Some(f) => Err(Error::Server(
            f.children()
                .find(|n| n.has_tag_name("faultstring"))
                .map_or_else(|| "SOAP fault".into(), |n| text(&n)),
        )),
        None => Ok(()),
    }
}

fn is(node: &Node, namespace: &str, name: &str) -> bool {
    node.tag_name().namespace() == Some(namespace) && node.tag_name().name() == name
}

fn child<'a>(node: &Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    node.children().find(|n| is(n, TYPES, name))
}

fn text(node: &Node) -> String {
    node.text().unwrap_or_default().to_owned()
}

/// Text and attribute values as XML writes them.
fn escape(text: &str) -> String {
    text.chars()
        .filter(|&c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'))
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A body cut at [`BODY_LIMIT`] characters, so fifty newsletters stay far below what the app reads from the helper.
fn clip(body: &str) -> String {
    match body.char_indices().nth(BODY_LIMIT) {
        Some((at, _)) => format!("{}…", &body[..at]),
        None => body.to_owned(),
    }
}

/// A one-line preview: invisible characters dropped, runs of whitespace one space. Newsletters pad the text a client
/// previews with zero-width joiners and soft hyphens so it stops at their teaser.
fn tidy(text: &str) -> String {
    let visible: String = text
        .chars()
        .filter(|c| !matches!(c, '\u{ad}' | '\u{34f}' | '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{feff}'))
        .collect();
    visible.split_whitespace().collect::<Vec<_>>().join(" ")
}
