//! Opening a message: one `GetItem` for the HTML body, its attachments and its recipients, what a sync's headers
//! lack.

use pmail_core::{Attachment, Authentication, Checker, Origin};
use roxmltree::Node;

use crate::soap::{self, TYPES, child, is, text};
use crate::{Error, mail};

/// A message as the reader shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opened {
    /// The page the reading pane shows: cleaned of scripts and redirects, its inline pictures drawn in. As
    /// [`parse_message`] answers it, the body as the server sent it.
    pub html: String,
    /// Comma-separated addresses.
    pub to: String,
    pub cc: String,
    pub reply_to: String,
    /// The files the person was sent, not the pictures the body shows.
    pub attachments: Vec<Attachment>,
}

/// The message's HTML body, attachments and recipients.
#[must_use]
pub fn get_message(id: &str) -> String {
    soap::envelope(&format!(
        r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:BodyType>HTML</t:BodyType><t:AdditionalProperties><t:FieldURI FieldURI="item:Body"/><t:FieldURI FieldURI="item:Attachments"/><t:FieldURI FieldURI="message:ToRecipients"/><t:FieldURI FieldURI="message:CcRecipients"/><t:FieldURI FieldURI="message:ReplyTo"/></t:AdditionalProperties></m:ItemShape><m:ItemIds>{}</m:ItemIds></m:GetItem>"#,
        soap::item_ids(&[id.to_owned()])
    ))
}

/// The message [`get_message`] answered, its body as the server sent it, and the ids of the pictures the body
/// shows by `cid:`, for [`soap::get_attachments`].
///
/// # Errors
/// [`Error::Server`] when the message is gone or the request refused, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_message(xml: &str) -> Result<(Opened, Vec<String>), Error> {
    let doc = soap::parse(xml)?;
    let item = soap::first_item(&doc)?;
    let body = soap::body(&item);
    let attachments = child(&item, "Attachments")
        .into_iter()
        .flat_map(|a| a.children())
        .filter(|n| is(n, TYPES, "FileAttachment"))
        .filter(|n| !shown(n, &body.html))
        .map(|n| {
            let field = |name| child(&n, name).map_or_default(|c| text(&c));
            Attachment {
                id: child(&n, "AttachmentId")
                    .and_then(|a| a.attribute("Id"))
                    .unwrap_or_default()
                    .to_owned(),
                name: field("Name"),
                size: mail::size(field("Size").parse().unwrap_or(0)),
            }
        })
        .collect();
    let opened = Opened {
        to: addresses(&item, "ToRecipients"),
        cc: addresses(&item, "CcRecipients"),
        reply_to: addresses(&item, "ReplyTo"),
        attachments,
        html: body.html,
    };
    Ok((opened, body.inline))
}

/// The address of the mailbox a message is from (`PidTagSentRepresentingSmtpAddress`), which Exchange keeps for a
/// sender of its own even where it names them by their internal address.
const FROM_SMTP: &str = r#"<t:ExtendedFieldURI PropertyTag="0x5D02" PropertyType="String"/>"#;

/// The message's sender, recipients and headers, without its body.
#[must_use]
pub fn get_origin(id: &str) -> String {
    soap::envelope(&format!(
        r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties><t:FieldURI FieldURI="item:InternetMessageHeaders"/><t:FieldURI FieldURI="message:From"/><t:FieldURI FieldURI="message:Sender"/><t:FieldURI FieldURI="message:ToRecipients"/><t:FieldURI FieldURI="message:CcRecipients"/>{FROM_SMTP}</t:AdditionalProperties></m:ItemShape><m:ItemIds>{}</m:ItemIds></m:GetItem>"#,
        soap::item_ids(&[id.to_owned()])
    ))
}

/// What [`get_origin`] was answered.
///
/// # Errors
/// As [`parse_message`].
pub fn parse_origin(xml: &str) -> Result<Origin, Error> {
    let doc = soap::parse(xml)?;
    let item = soap::first_item(&doc)?;
    let headers: Vec<(String, String)> = child(&item, "InternetMessageHeaders")
        .into_iter()
        .flat_map(|all| all.children())
        .filter(|n| is(n, TYPES, "InternetMessageHeader"))
        .map(|n| (n.attribute("HeaderName").unwrap_or_default().to_owned(), text(&n)))
        .collect();
    let from = ["From", "Sender"]
        .iter()
        .find(|name| child(&item, name).is_some())
        .map_or_default(|name| addresses(&item, name));
    let from = if from.is_empty() {
        child(&item, "ExtendedProperty")
            .and_then(|p| child(&p, "Value"))
            .map_or_default(|v| text(&v))
    } else {
        from
    };
    Ok(Origin {
        authentication: Authentication::read(Checker::Exchange, &headers, &from),
        from,
        to: addresses(&item, "ToRecipients"),
        cc: addresses(&item, "CcRecipients"),
    })
}

/// Whether the attachment is part of the body rather than a file: marked inline, or a picture the HTML shows by
/// its content id (Exchange often leaves those unmarked).
fn shown(attachment: &Node, html: &str) -> bool {
    let field = |name| child(attachment, name).map_or_default(|c| text(&c));
    let content_id = field("ContentId");
    field("IsInline") == "true" || (!content_id.is_empty() && html.contains(&format!("cid:{content_id}")))
}

/// The SMTP addresses in one of the item's recipient lists, comma-separated; an Exchange-internal (`EX`) one,
/// which means nothing outside the server, is left out.
fn addresses(item: &Node, list: &str) -> String {
    child(item, list)
        .into_iter()
        .flat_map(|l| l.children().filter(|n| is(n, TYPES, "Mailbox")).collect::<Vec<_>>())
        .filter(|m| child(m, "RoutingType").is_none_or(|r| text(&r) != "EX"))
        .filter_map(|m| child(&m, "EmailAddress").map(|a| text(&a)))
        .filter(|a| !a.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}
