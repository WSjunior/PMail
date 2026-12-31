//! Reading a whole message for the reader: the page shown, its recipients, its attachments and their files.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use mail_parser::{MessageParser, MessagePart};
use pmail_core::html::{self, Picture};
use pmail_core::{Attachment, Authentication, Checker, Origin};

use crate::header::addresses;

/// How much of the text the preview keeps.
const PREVIEW: usize = 200;

/// A message as the reader shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opened {
    /// The page: the HTML body (a plain one turned into HTML), cleaned, its `cid:` pictures drawn from the
    /// message's own parts.
    pub html: String,
    /// Comma-separated addresses.
    pub to: String,
    pub cc: String,
    pub reply_to: String,
    /// The files it carries; each id is what [`attachment`] takes back. Pictures the HTML draws are not listed.
    pub attachments: Vec<Attachment>,
    pub preview: String,
}

/// Reads a raw message.
#[must_use]
pub fn open(raw: &[u8]) -> Opened {
    let Some(message) = MessageParser::new().parse(raw) else {
        return Opened {
            html: html::page("", &[]),
            ..Opened::default()
        };
    };
    let body = message.body_html(0).unwrap_or_default();
    let pictures: Vec<Picture> = message.parts().filter_map(|part| picture(&part)).collect();
    let text = message.body_text(0).unwrap_or_default();
    Opened {
        html: html::page(&body, &pictures),
        to: addresses(message.to()),
        cc: addresses(message.cc()),
        reply_to: addresses(message.reply_to()),
        attachments: message
            .attachments()
            .enumerate()
            .filter(|(_, part)| !drawn(part))
            .map(|(i, part)| Attachment {
                id: i.to_string(),
                name: part.attachment_name().unwrap_or("anexo").to_owned(),
                size: pmail_core::mail::size(part.decoded().len() as u64),
            })
            .collect(),
        preview: pmail_core::mail::tidy(&text).chars().take(PREVIEW).collect(),
    }
}

/// The decoded bytes of the attachment [`open`] listed with `id`.
#[must_use]
pub fn attachment(raw: &[u8], id: &str) -> Option<Vec<u8>> {
    let index: usize = id.parse().ok()?;
    let message = MessageParser::new().parse(raw)?;
    message.attachments().nth(index).map(|part| part.decoded().into_owned())
}

/// Who a message is from and to, by its raw headers, and what the server (`checker`) found of its sender.
#[must_use]
pub fn origin(headers: &[u8], checker: Checker) -> Origin {
    let Some(message) = MessageParser::new().parse_headers(headers) else {
        return Origin::default();
    };
    let all: Vec<(String, String)> = message
        .headers()
        .iter()
        .map(|h| {
            (
                h.raw_name().to_owned(),
                String::from_utf8_lossy(h.raw_value()).into_owned(),
            )
        })
        .collect();
    let from = message
        .from()
        .and_then(|list| list.first())
        .and_then(|from| from.address().map(str::to_owned))
        .unwrap_or_default();
    Origin {
        authentication: Authentication::read(checker, &all, &from),
        from,
        to: addresses(message.to()),
        cc: addresses(message.cc()),
    }
}

/// A picture the HTML draws by its `Content-ID`, not a file to list.
fn drawn(part: &MessagePart<'_>) -> bool {
    let attached = part
        .content_disposition()
        .is_some_and(|d| d.ctype().eq_ignore_ascii_case("attachment"));
    let image = part
        .content_type()
        .is_some_and(|t| t.ctype().eq_ignore_ascii_case("image"));
    part.content_id().is_some() && image && !attached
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

#[cfg(test)]
mod tests {
    use super::*;

    const MIXED: &str = "From: Ana <ana@x.com>\r\nTo: bia@x.com, Caio <caio@x.com>\r\nCc: dani@x.com\r\n\
        Reply-To: lista@x.com\r\nSubject: Fotos\r\nMIME-Version: 1.0\r\n\
        Content-Type: multipart/mixed; boundary=\"m\"\r\n\r\n\
        --m\r\nContent-Type: multipart/related; boundary=\"r\"\r\n\r\n\
        --r\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Olá <img src=\"cid:logo@x\"></p>\r\n\
        --r\r\nContent-Type: image/png\r\nContent-ID: <logo@x>\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw==\r\n\
        --r--\r\n\
        --m\r\nContent-Type: text/plain; name=\"nota.txt\"\r\nContent-Disposition: attachment; filename=\"nota.txt\"\r\n\r\n\
        conteudo da nota\r\n--m--\r\n";

    #[test]
    fn the_reader_gets_the_page_recipients_and_files_but_not_the_drawn_picture() {
        let opened = open(MIXED.as_bytes());

        assert_eq!(opened.to, "bia@x.com, caio@x.com");
        assert_eq!(opened.cc, "dani@x.com");
        assert_eq!(opened.reply_to, "lista@x.com");
        assert_eq!(opened.attachments.len(), 1);
        assert_eq!(opened.attachments[0].name, "nota.txt");
        assert!(opened.html.contains("Olá"));
        assert!(opened.html.contains("data:image/png;base64,iVBORw=="));
        assert_eq!(opened.preview, "Olá");
    }

    #[test]
    fn an_attachment_comes_back_by_the_id_open_gave_it() {
        let opened = open(MIXED.as_bytes());

        let file = attachment(MIXED.as_bytes(), &opened.attachments[0].id);

        assert_eq!(file.as_deref(), Some(&b"conteudo da nota"[..]));
        assert_eq!(attachment(MIXED.as_bytes(), "9"), None);
    }
}
