//! A message's list entry from a `FETCH`: its header fields, flags, date and size, the attachment mark from its
//! body structure, and a preview read from the start of its first text part.

use imap::types::{Fetch, Flag};
use imap_proto::types::{BodyContentCommon, BodyContentSinglePart, BodyStructure, ContentEncoding};
use mail_parser::MessageParser;
use pmail_core::sync::Header;

/// What a header fetch asks for: everything the list shows but the preview.
pub(crate) const ITEMS: &str = "(UID FLAGS INTERNALDATE RFC822.SIZE BODYSTRUCTURE \
     BODY.PEEK[HEADER.FIELDS (MESSAGE-ID FROM TO CC REPLY-TO SUBJECT)])";

/// How much of the text the preview keeps.
const PREVIEW: usize = 200;

/// How far an HTML part is read when its first bytes gave no text (styles, scripts).
pub(crate) const FURTHER: usize = 65536;

/// The entry for a fetched message, its preview still empty; none without a UID.
pub(crate) fn header(fetch: &Fetch<'_>) -> Option<Header> {
    let uid = fetch.uid?;
    let state = Header {
        id: uid.to_string(),
        received: fetch.internal_date().map_or(0, |d| d.timestamp()),
        unread: !fetch.flags().contains(&Flag::Seen),
        flagged: fetch.flags().contains(&Flag::Flagged),
        has_attachment: fetch.bodystructure().is_some_and(has_attachment),
        size: fetch.size.map_or(0, u64::from),
        ..Header::default()
    };
    let Some(message) = fetch.header().and_then(|h| MessageParser::new().parse_headers(h)) else {
        return Some(state);
    };
    let from = message.from().and_then(|list| list.first());
    Some(Header {
        message_id: message.message_id().unwrap_or_default().to_owned(),
        from_name: from
            .as_ref()
            .and_then(mail_parser::Mailbox::name)
            .unwrap_or_default()
            .to_owned(),
        from_address: from
            .as_ref()
            .and_then(mail_parser::Mailbox::address)
            .unwrap_or_default()
            .to_owned(),
        to: addresses(message.to()),
        cc: addresses(message.cc()),
        reply_to: addresses(message.reply_to()),
        subject: message.subject().unwrap_or_default().to_owned(),
        ..state
    })
}

/// A header's addresses, comma-separated.
pub(crate) fn addresses(list: Option<mail_parser::AddressList<'_>>) -> String {
    list.map_or_default(|l| l.mailboxes().filter_map(|m| m.address()).collect::<Vec<_>>().join(", "))
}

/// Whether the body structure lists an attachment. A picture the HTML draws inline is not one.
pub(crate) fn has_attachment(structure: &BodyStructure<'_>) -> bool {
    match structure {
        BodyStructure::Multipart { bodies, .. } => bodies.iter().any(has_attachment),
        BodyStructure::Basic { common, other, .. }
        | BodyStructure::Text { common, other, .. }
        | BodyStructure::Message { common, other, .. } => attached(common, other),
    }
}

fn attached(common: &BodyContentCommon<'_>, other: &BodyContentSinglePart<'_>) -> bool {
    let kind = common.disposition.as_ref().map(|d| d.ty.to_ascii_lowercase());
    if kind.as_deref() == Some("attachment") {
        return true;
    }
    let inline_picture = other.id.is_some();
    let named = has_param(
        common.disposition.as_ref().and_then(|d| d.params.as_deref()),
        "filename",
    ) || has_param(common.ty.params.as_deref(), "name");
    kind.is_none() && named && !inline_picture
}

fn has_param(params: Option<&[(std::borrow::Cow<'_, str>, std::borrow::Cow<'_, str>)]>, key: &str) -> bool {
    params.is_some_and(|p| {
        p.iter()
            .any(|(k, _)| k.eq_ignore_ascii_case(key) || k.to_ascii_lowercase().starts_with(&format!("{key}*")))
    })
}

/// The part a preview is read from: the first `text/plain` that is no attachment, else the first `text/html`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct TextPart {
    /// Its section number, as `BODY[...]` names it ("1", "1.2").
    pub section: String,
    pub html: bool,
    pub charset: String,
    pub encoding: String,
}

impl TextPart {
    /// How many of its bytes to fetch: HTML spends its start on styles.
    pub(crate) fn budget(&self) -> usize {
        if self.html { 8192 } else { 2048 }
    }
}

/// The part a message's preview comes from.
pub(crate) fn text_part(structure: &BodyStructure<'_>) -> Option<TextPart> {
    let mut found = Vec::new();
    texts(structure, &mut Vec::new(), &mut found);
    found.iter().find(|p| !p.html).or_else(|| found.first()).cloned()
}

fn texts(structure: &BodyStructure<'_>, path: &mut Vec<u32>, found: &mut Vec<TextPart>) {
    match structure {
        BodyStructure::Multipart { bodies, .. } => {
            for (i, body) in bodies.iter().enumerate() {
                path.push(u32::try_from(i + 1).unwrap_or(u32::MAX));
                texts(body, path, found);
                path.pop();
            }
        }
        BodyStructure::Text { common, other, .. } => {
            let subtype = common.ty.subtype.to_ascii_lowercase();
            let attachment = common
                .disposition
                .as_ref()
                .is_some_and(|d| d.ty.eq_ignore_ascii_case("attachment"));
            if attachment || !(subtype == "plain" || subtype == "html") {
                return;
            }
            let section = if path.is_empty() {
                "1".to_owned()
            } else {
                path.iter().map(u32::to_string).collect::<Vec<_>>().join(".")
            };
            let charset = common
                .ty
                .params
                .as_deref()
                .and_then(|p| p.iter().find(|(k, _)| k.eq_ignore_ascii_case("charset")))
                .map_or_else(|| "us-ascii".to_owned(), |(_, v)| v.to_string());
            let encoding = match &other.transfer_encoding {
                ContentEncoding::Base64 => "base64".to_owned(),
                ContentEncoding::QuotedPrintable => "quoted-printable".to_owned(),
                ContentEncoding::EightBit => "8bit".to_owned(),
                ContentEncoding::Binary => "binary".to_owned(),
                ContentEncoding::SevenBit => "7bit".to_owned(),
                ContentEncoding::Other(other) => other.to_string(),
            };
            found.push(TextPart {
                section,
                html: subtype == "html",
                charset,
                encoding,
            });
        }
        BodyStructure::Basic { .. } | BodyStructure::Message { .. } => {}
    }
}

/// The preview from the first bytes of a text part, decoded from its transfer encoding and charset, HTML turned
/// into text.
pub(crate) fn preview(part: &TextPart, start: &[u8]) -> String {
    let mut start = start;
    if part.encoding.eq_ignore_ascii_case("base64") {
        // A cut base64 run decodes only up to its last whole line, or its last whole quantum on one long line.
        start = match start.iter().rposition(|&b| b == b'\n') {
            Some(end) => &start[..=end],
            None => &start[..start.len() - start.len() % 4],
        };
    }
    let kind = if part.html { "html" } else { "plain" };
    let mut raw = format!(
        "Content-Type: text/{kind}; charset=\"{}\"\r\nContent-Transfer-Encoding: {}\r\n\r\n",
        part.charset.replace('"', ""),
        part.encoding
    )
    .into_bytes();
    raw.extend_from_slice(start);
    let text = MessageParser::new()
        .parse(&raw)
        .and_then(|m| m.body_text(0).map(std::borrow::Cow::into_owned))
        .unwrap_or_default();
    pmail_core::mail::tidy(&text).chars().take(PREVIEW).collect()
}

#[cfg(test)]
mod tests {
    use imap_proto::{AttributeValue, Response};

    use super::*;

    fn structure(text: &str) -> BodyStructure<'static> {
        let line = format!("* 1 FETCH (BODYSTRUCTURE {text})\r\n");
        let (_, response) = imap_proto::parser::parse_response(line.as_bytes()).unwrap();
        let Response::Fetch(_, attributes) = response else {
            panic!("not a fetch");
        };
        attributes
            .into_iter()
            .find_map(|a| match a {
                AttributeValue::BodyStructure(s) => Some(s.into_owned()),
                _ => None,
            })
            .unwrap()
    }

    const ALTERNATIVE_WITH_PDF: &str = "(((\"TEXT\" \"PLAIN\" (\"CHARSET\" \"utf-8\") NIL NIL \"BASE64\" 120 2 NIL NIL NIL)\
         (\"TEXT\" \"HTML\" (\"CHARSET\" \"utf-8\") NIL NIL \"QUOTED-PRINTABLE\" 300 6 NIL NIL NIL) \"ALTERNATIVE\" \
         (\"BOUNDARY\" \"b2\") NIL NIL)(\"APPLICATION\" \"PDF\" (\"NAME\" \"nota.pdf\") NIL NIL \"BASE64\" 5000 NIL \
         (\"ATTACHMENT\" (\"FILENAME\" \"nota.pdf\")) NIL) \"MIXED\" (\"BOUNDARY\" \"b1\") NIL NIL)";

    #[test]
    fn the_preview_comes_from_the_plain_part_inside_the_alternative() {
        let structure = structure(ALTERNATIVE_WITH_PDF);

        assert_eq!(
            text_part(&structure),
            Some(TextPart {
                section: "1.1".into(),
                html: false,
                charset: "utf-8".into(),
                encoding: "base64".into()
            })
        );
        assert!(has_attachment(&structure));
    }

    #[test]
    fn a_single_html_body_is_section_one_and_has_no_attachment() {
        let structure = structure(
            "(\"TEXT\" \"HTML\" (\"CHARSET\" \"iso-8859-1\") NIL NIL \"QUOTED-PRINTABLE\" 900 20 NIL NIL NIL)",
        );

        let part = text_part(&structure).unwrap();

        assert_eq!((part.section.as_str(), part.html), ("1", true));
        assert!(!has_attachment(&structure));
    }

    #[test]
    fn an_inline_picture_is_no_attachment() {
        let structure = structure(
            "((\"TEXT\" \"HTML\" (\"CHARSET\" \"utf-8\") NIL NIL \"7BIT\" 10 1 NIL NIL NIL)\
             (\"IMAGE\" \"PNG\" (\"NAME\" \"logo.png\") \"<logo@x>\" NIL \"BASE64\" 400 NIL (\"INLINE\" NIL) NIL) \
             \"RELATED\" (\"BOUNDARY\" \"r\") NIL NIL)",
        );

        assert!(!has_attachment(&structure));
    }

    #[test]
    fn a_cut_base64_start_decodes_up_to_its_last_whole_line() {
        let part = TextPart {
            section: "1".into(),
            html: false,
            charset: "utf-8".into(),
            encoding: "base64".into(),
        };

        // "Olá, reunião amanhã às 10h.\n" in base64, then half a line.
        let preview = preview(&part, b"T2zDoSwgcmV1bmnDo28gYW1hbmjDoyDDoHMgMTBoLgo=\r\nT2zDoSwgcmV1");

        assert_eq!(preview, "Olá, reunião amanhã às 10h.");
    }

    #[test]
    fn a_cut_base64_start_on_one_long_line_decodes_its_whole_quanta() {
        let part = TextPart {
            section: "1".into(),
            html: false,
            charset: "utf-8".into(),
            encoding: "base64".into(),
        };

        let preview = preview(&part, b"T2zDoSwgbXVuZG8hIFR1ZG8gYmVtPw");

        assert_eq!(preview, "Olá, mundo! Tudo bem");
    }

    #[test]
    fn quoted_printable_latin1_and_html_are_read_as_text() {
        let latin = TextPart {
            section: "1".into(),
            html: true,
            charset: "iso-8859-1".into(),
            encoding: "quoted-printable".into(),
        };

        let preview = preview(
            &latin,
            b"<html><head><style>p{color:red}</style></head><body><p>Ol=E1, Jo=E3o</p></body></html>",
        );

        assert_eq!(preview, "Olá, João");
    }
}
