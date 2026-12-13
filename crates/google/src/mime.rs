//! Reading a message Gmail hands over: its head for the list, its attachment from the IMAP body structure, the page
//! the reader shows and an attachment's file.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use imap_proto::types::{BodyContentCommon, BodyContentSinglePart, BodyStructure, ContentEncoding};
use mail_parser::{MessageParser, MessagePart};
use pmail_core::html::{self, Picture};

/// How much of the text the list's preview keeps.
const PREVIEW: usize = 200;

/// What the list shows of a message, from its first bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Head {
    /// Without its angle brackets.
    pub message_id: Option<String>,
    pub from_name: String,
    pub from_address: String,
    pub subject: String,
    pub preview: String,
    /// The `Reply-To` addresses, comma-separated; empty when it has none.
    pub reply_to: String,
    /// The `To` addresses, comma-separated.
    pub to: String,
}

/// The head of a message from its raw bytes, whole or cut short.
#[must_use]
pub fn head(raw: &[u8]) -> Head {
    let Some(message) = MessageParser::new().parse(raw) else {
        return Head::default();
    };
    let from = message.from().and_then(|list| list.first());
    let text = message.body_text(0).unwrap_or_default();
    Head {
        message_id: message.message_id().map(str::to_owned),
        from_name: from.and_then(|f| f.name()).unwrap_or_default().to_owned(),
        from_address: from.and_then(|f| f.address()).unwrap_or_default().to_owned(),
        subject: message.subject().unwrap_or_default().to_owned(),
        preview: pmail_core::mail::tidy(&text).chars().take(PREVIEW).collect(),
        reply_to: addresses(message.reply_to()),
        to: addresses(message.to()),
    }
}

/// A header's addresses, comma-separated.
fn addresses(list: Option<mail_parser::AddressList<'_>>) -> String {
    list.map_or_default(|l| l.mailboxes().filter_map(|m| m.address()).collect::<Vec<_>>().join(", "))
}

/// The first attachment the body structure lists, with its size as the chip writes it. A picture the HTML draws
/// inline is not one.
#[must_use]
pub fn attachment(structure: &BodyStructure<'_>) -> Option<(String, String)> {
    match structure {
        BodyStructure::Multipart { bodies, .. } => bodies.iter().find_map(attachment),
        BodyStructure::Basic { common, other, .. }
        | BodyStructure::Text { common, other, .. }
        | BodyStructure::Message { common, other, .. } => single(common, other),
    }
}

fn single(common: &BodyContentCommon<'_>, other: &BodyContentSinglePart<'_>) -> Option<(String, String)> {
    let disposition = common.disposition.as_ref();
    let kind = disposition.map(|d| d.ty.to_ascii_lowercase());
    let inline_picture = other.id.is_some() && kind.as_deref() != Some("attachment");
    if inline_picture {
        return None;
    }
    let name = disposition
        .and_then(|d| param(d.params.as_deref(), "filename"))
        .or_else(|| param(common.ty.params.as_deref(), "name"))
        .filter(|_| kind.as_deref() == Some("attachment") || kind.is_none())?;
    let octets = u64::from(other.octets);
    let bytes = match other.transfer_encoding {
        ContentEncoding::Base64 => octets * 3 / 4,
        _ => octets,
    };
    Some((name, pmail_core::mail::size(bytes)))
}

/// A parameter's value, decoded: RFC 2231's `name*=charset''text` and RFC 2047's encoded words.
fn param(params: Option<&[(std::borrow::Cow<'_, str>, std::borrow::Cow<'_, str>)]>, key: &str) -> Option<String> {
    let params = params?;
    let extended = format!("{key}*");
    if let Some((_, value)) = params.iter().find(|(k, _)| k.eq_ignore_ascii_case(&extended)) {
        let text = value.splitn(3, '\'').nth(2).unwrap_or(value);
        return Some(crate::oauth::decode(text, false));
    }
    let (_, value) = params.iter().find(|(k, _)| k.eq_ignore_ascii_case(key))?;
    Some(if value.contains("=?") {
        words(value)
    } else {
        value.to_string()
    })
}

/// RFC 2047 encoded words, read through a header mail-parser decodes.
fn words(text: &str) -> String {
    let header = format!("Subject: {text}\r\n\r\n");
    MessageParser::new()
        .parse_headers(header.as_bytes())
        .and_then(|m| m.subject().map(str::to_owned))
        .unwrap_or_else(|| text.to_owned())
}

/// The page the reader shows: the HTML body (a plain one turned into HTML), cleaned, its `cid:` pictures drawn from
/// the message's own parts.
#[must_use]
pub fn page(raw: &[u8]) -> String {
    let Some(message) = MessageParser::new().parse(raw) else {
        return html::page("", &[]);
    };
    let body = message.body_html(0).unwrap_or_default();
    let pictures: Vec<Picture> = message.parts().filter_map(|part| picture(&part)).collect();
    html::page(&body, &pictures)
}

fn picture(part: &MessagePart<'_>) -> Option<Picture> {
    let id = part.content_id()?;
    let kind = part.content_type()?;
    if !kind.ctype().eq_ignore_ascii_case("image") {
        return None;
    }
    Some(Picture {
        content_id: id.to_owned(),
        content_type: format!("image/{}", kind.subtype().unwrap_or("png")),
        content: STANDARD.encode(part.decoded()),
    })
}

/// The decoded bytes of the attachment named `name`.
#[must_use]
pub fn file(raw: &[u8], name: &str) -> Option<Vec<u8>> {
    let message = MessageParser::new().parse(raw)?;
    message
        .attachments()
        .find(|part| part.attachment_name() == Some(name))
        .map(|part| part.decoded().into_owned())
}
