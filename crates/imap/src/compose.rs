//! Writing a message as Thunderbird writes it: a reply carries the original's `Message-ID` in `In-Reply-To` and
//! `References` and quotes it under "Em <data>, <nome> escreveu:", a reply to all adds its other recipients, and a
//! forward heads it with its fields and carries its attachments.

use chrono::{DateTime, FixedOffset};
use lettre::Address;
use lettre::message::header::{ContentType, Header, HeaderName, HeaderValue};
use lettre::message::{Attachment, Mailbox, Mailboxes, MessageBuilder, MultiPart, SinglePart};
use mail_parser::{AddressList, Message as ParsedMessage, MessageParser};
use pmail_core::html::escape;
use pmail_core::mail::line;

use crate::Error;

/// How a message answers the one it was written from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Respond {
    Reply,
    ReplyAll,
    Forward,
}

/// A message as the compose window leaves it.
pub struct Outgoing<'a> {
    /// Comma-separated addresses, as typed.
    pub to: &'a str,
    pub cc: &'a str,
    pub subject: &'a str,
    pub html: &'a str,
    /// The identity's "Responder para": where answers go instead of the sender; empty for none.
    pub reply_to: &'a str,
    /// The identity's "Organização"; empty for none.
    pub organization: &'a str,
}

/// A message ready to send and to file in Sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Composed {
    /// The whole message, as it goes over SMTP and into an `APPEND`.
    pub raw: Vec<u8>,
    /// The envelope's sender: the address alone.
    pub from: String,
    /// The envelope's recipients: every `To` and `Cc` address.
    pub to: Vec<String>,
}

/// The message to send from `me` (an address, or `Name <address>`), answering `answers`' raw original; the
/// original's date is written in `here`.
///
/// # Errors
/// [`Error::Compose`] when an address does not parse or the original cannot be read.
pub fn compose(
    me: &str,
    outgoing: &Outgoing<'_>,
    answers: Option<(Respond, &[u8])>,
    here: FixedOffset,
) -> Result<Composed, Error> {
    let from: Mailbox = me
        .parse()
        .map_err(|_| Error::Compose(format!("endereço inválido: {me}")))?;
    let own = from.email.clone();
    let mut to = typed(outgoing.to)?;
    let mut cc = typed(outgoing.cc)?;
    let mut html = outgoing.html.to_owned();
    let mut files = Vec::new();
    let mut builder = lettre::Message::builder()
        .from(from)
        .subject(outgoing.subject)
        .message_id(None);
    if let Some((how, raw)) = answers {
        let original = MessageParser::new()
            .parse(raw)
            .ok_or_else(|| Error::Compose("não li a mensagem original".into()))?;
        let below = if how == Respond::Forward {
            files = attachments(&original)?;
            forwarded(&original, here)
        } else {
            builder = threaded(builder, &original);
            if how == Respond::ReplyAll {
                add_others(&original, &own, &mut to, &mut cc);
            }
            quoted(&original, here)
        };
        html = match html.rfind("</body>") {
            Some(end) => format!("{}{below}{}", &html[..end], &html[end..]),
            None => html + &below,
        };
    }
    for m in typed(outgoing.reply_to)? {
        builder = builder.reply_to(m);
    }
    if !outgoing.organization.trim().is_empty() {
        builder = builder.header(Organization(outgoing.organization.trim().to_owned()));
    }
    for m in to {
        builder = builder.to(m);
    }
    for m in cc {
        builder = builder.cc(m);
    }
    let body = SinglePart::html(html);
    let built = if files.is_empty() {
        builder.singlepart(body)
    } else {
        let mut mixed = MultiPart::mixed().singlepart(body);
        for file in files {
            mixed = mixed.singlepart(file);
        }
        builder.multipart(mixed)
    };
    let message = built.map_err(|e| Error::Compose(e.to_string()))?;
    Ok(Composed {
        raw: message.formatted(),
        from: own.to_string(),
        to: message.envelope().to().iter().map(ToString::to_string).collect(),
    })
}

/// The `Organization` header (RFC 4021), Thunderbird's identity "Organização".
#[derive(Debug, Clone)]
struct Organization(String);

impl Header for Organization {
    fn name() -> HeaderName {
        HeaderName::new_from_ascii_str("Organization")
    }

    fn parse(s: &str) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Ok(Self(s.to_owned()))
    }

    fn display(&self) -> HeaderValue {
        HeaderValue::new(Self::name(), self.0.clone())
    }
}

/// A reply's `In-Reply-To` and `References`, chaining the original's (its `In-Reply-To` when it has no
/// `References`).
fn threaded(builder: MessageBuilder, original: &ParsedMessage<'_>) -> MessageBuilder {
    let Some(id) = original.message_id() else {
        return builder;
    };
    let mut chain: Vec<String> = original
        .references()
        .or_else(|| original.in_reply_to())
        .map_or_default(|l| l.iter().map(|r| format!("<{r}>")).collect());
    chain.push(format!("<{id}>"));
    builder.in_reply_to(format!("<{id}>")).references(chain.join(" "))
}

/// A reply to all: the original's other recipients join `to` and `cc`, without `own` and without repeats.
fn add_others(original: &ParsedMessage<'_>, own: &Address, to: &mut Vec<Mailbox>, cc: &mut Vec<Mailbox>) {
    let taken = |list: &[Mailbox], m: &Mailbox| &m.email == own || list.iter().any(|other| other.email == m.email);
    for m in mailboxes(original.to()) {
        if !taken(to, &m) {
            to.push(m);
        }
    }
    for m in mailboxes(original.cc()) {
        if !taken(to, &m) && !taken(cc, &m) {
            cc.push(m);
        }
    }
}

/// The original under "Em <data>, <nome> escreveu:", as Thunderbird quotes it.
fn quoted(original: &ParsedMessage<'_>, here: FixedOffset) -> String {
    let sender = original.from().and_then(|l| l.first());
    let name = sender
        .and_then(|s| s.name().or_else(|| s.address()))
        .unwrap_or_default();
    format!(
        "<div class=\"moz-cite-prefix\">Em {}, {} escreveu:<br></div><blockquote type=\"cite\">{}</blockquote>",
        dated(original, here),
        escape(name),
        inner(original)
    )
}

/// The original headed by its fields, as Thunderbird forwards it inline.
fn forwarded(original: &ParsedMessage<'_>, here: FixedOffset) -> String {
    let field = |label: &str, value: &str| format!("{label}: {}<br>", escape(value));
    let cc = written(original.cc());
    let header = [
        field("Assunto", original.subject().unwrap_or_default()),
        field("Data", &dated(original, here)),
        field("De", &written(original.from())),
        field("Para", &written(original.to())),
        if cc.is_empty() { String::new() } else { field("Cc", &cc) },
    ]
    .concat();
    format!(
        "<div class=\"moz-forward-container\"><br>-------- Mensagem encaminhada --------<br>{header}<br>{}</div>",
        inner(original)
    )
}

/// The original's attachments, to go along with a forward.
fn attachments(original: &ParsedMessage<'_>) -> Result<Vec<SinglePart>, Error> {
    original
        .attachments()
        .map(|part| {
            let name = part.attachment_name().unwrap_or("anexo").to_owned();
            let kind = part
                .content_type()
                .and_then(|t| ContentType::parse(&format!("{}/{}", t.ctype(), t.subtype()?)).ok())
                .map_or_else(|| ContentType::parse("application/octet-stream"), Ok)
                .map_err(|e| Error::Compose(e.to_string()))?;
            Ok(Attachment::new(name).body(part.decoded().into_owned(), kind))
        })
        .collect()
}

fn dated(original: &ParsedMessage<'_>, here: FixedOffset) -> String {
    original
        .date()
        .and_then(|d| DateTime::from_timestamp(d.to_timestamp(), 0))
        .map_or_default(|d| d.with_timezone(&here).format("%d/%m/%Y %H:%M").to_string())
}

fn inner(original: &ParsedMessage<'_>) -> String {
    inner_body(&original.body_html(0).unwrap_or_default()).to_owned()
}

fn typed(list: &str) -> Result<Vec<Mailbox>, Error> {
    if list.trim().is_empty() {
        return Ok(Vec::new());
    }
    list.parse::<Mailboxes>()
        .map(|m| m.into_iter().collect())
        .map_err(|_| Error::Compose(format!("endereço inválido: {list}")))
}

/// The original's mailboxes that lettre takes; one it cannot parse is left out.
fn mailboxes(list: Option<AddressList<'_>>) -> Vec<Mailbox> {
    list.map_or_default(|l| {
        l.mailboxes()
            .filter_map(|m| {
                let email = m.address()?.parse().ok()?;
                Some(Mailbox::new(m.name().map(str::to_owned), email))
            })
            .collect()
    })
}

/// A header's addresses as a person reads them: `Name <address>`.
fn written(list: Option<AddressList<'_>>) -> String {
    list.map_or_default(|l| {
        l.mailboxes()
            .map(|m| match (m.name(), m.address()) {
                (Some(name), Some(address)) => line(name, address),
                (None, Some(address)) => address.to_owned(),
                (Some(name), None) => name.to_owned(),
                (None, None) => String::new(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    })
}

/// What sits inside an HTML document's `<body>`, or all of it when it has none.
fn inner_body(html: &str) -> &str {
    let lower = html.to_ascii_lowercase();
    let Some(open) = lower.find("<body") else {
        return html;
    };
    let Some(start) = lower[open..].find('>').map(|i| open + i + 1) else {
        return html;
    };
    let end = lower[start..].rfind("</body>").map_or(html.len(), |i| start + i);
    &html[start..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGINAL: &str = "Message-ID: <orig@x.com>\r\nReferences: <first@x.com>\r\nDate: Mon, 1 Dec 2026 13:30:00 +0000\r\n\
        From: Bia <bia@x.com>\r\nTo: ana@x.com, caio@x.com\r\nCc: dani@x.com\r\nSubject: Plano\r\nMIME-Version: 1.0\r\n\
        Content-Type: multipart/mixed; boundary=\"m\"\r\n\r\n\
        --m\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html><body><p>Segue o plano</p></body></html>\r\n\
        --m\r\nContent-Type: application/pdf; name=\"plano.pdf\"\r\nContent-Disposition: attachment; filename=\"plano.pdf\"\r\n\
        Content-Transfer-Encoding: base64\r\n\r\nJVBERi0=\r\n--m--\r\n";

    fn brasilia() -> FixedOffset {
        FixedOffset::west_opt(3 * 3600).unwrap()
    }

    fn outgoing<'a>(to: &'a str, subject: &'a str) -> Outgoing<'a> {
        Outgoing {
            to,
            cc: "",
            subject,
            html: "<html><body><p>Ok!</p></body></html>",
            reply_to: "",
            organization: "",
        }
    }

    fn text(composed: &Composed) -> String {
        String::from_utf8_lossy(&composed.raw).into_owned()
    }

    #[test]
    fn a_reply_threads_under_the_original_and_quotes_it_as_thunderbird() {
        let composed = compose(
            "Ana <ana@x.com>",
            &outgoing("bia@x.com", "Re: Plano"),
            Some((Respond::Reply, ORIGINAL.as_bytes())),
            brasilia(),
        )
        .unwrap();

        let raw = text(&composed);
        assert!(raw.contains("In-Reply-To: <orig@x.com>"), "{raw}");
        assert!(raw.contains("References: <first@x.com> <orig@x.com>"), "{raw}");
        assert!(raw.contains("Message-ID: <"), "{raw}");
        let parsed = MessageParser::new().parse(&composed.raw).unwrap();
        let html = parsed.body_html(0).unwrap();
        assert!(html.contains("<p>Ok!</p><div class=\"moz-cite-prefix\">Em 01/12/2026 10:30, Bia escreveu:"));
        assert!(html.contains("<blockquote type=\"cite\"><p>Segue o plano</p></blockquote>"));
        assert_eq!(composed.from, "ana@x.com");
        assert_eq!(composed.to, ["bia@x.com"]);
    }

    #[test]
    fn a_reply_to_all_adds_the_other_recipients_without_the_sender_itself() {
        let composed = compose(
            "ana@x.com",
            &outgoing("bia@x.com", "Re: Plano"),
            Some((Respond::ReplyAll, ORIGINAL.as_bytes())),
            brasilia(),
        )
        .unwrap();

        assert_eq!(composed.to, ["bia@x.com", "caio@x.com", "dani@x.com"]);
    }

    #[test]
    fn a_forward_heads_the_original_and_keeps_its_attachments() {
        let composed = compose(
            "ana@x.com",
            &outgoing("eva@y.com", "Enc: Plano"),
            Some((Respond::Forward, ORIGINAL.as_bytes())),
            brasilia(),
        )
        .unwrap();

        let parsed = MessageParser::new().parse(&composed.raw).unwrap();
        let html = parsed.body_html(0).unwrap();
        assert!(html.contains("-------- Mensagem encaminhada --------<br>Assunto: Plano<br>"));
        assert!(html.contains("De: Bia &lt;bia@x.com&gt;<br>"));
        assert_eq!(parsed.attachments().count(), 1);
        assert_eq!(
            parsed.attachments().next().unwrap().attachment_name(),
            Some("plano.pdf")
        );
        assert!(!text(&composed).contains("In-Reply-To"));
    }

    #[test]
    fn the_identity_s_reply_to_and_organization_go_out_with_the_message() {
        let message = Outgoing {
            reply_to: "Vendas <vendas@x.com>",
            organization: "Clínica Lima",
            ..outgoing("bia@x.com", "Plano")
        };

        let composed = compose("ana@x.com", &message, None, brasilia()).unwrap();

        let parsed = MessageParser::new()
            .header(mail_parser::HeaderName::Organization, mail_parser::HeaderForm::Text)
            .parse(&composed.raw)
            .unwrap();
        let reply_to = parsed.reply_to().and_then(|l| l.first()).and_then(|a| a.address());
        let organization = parsed.headers().value("Organization").and_then(|v| v.as_text());
        assert_eq!((reply_to, organization), (Some("vendas@x.com"), Some("Clínica Lima")));
    }

    #[test]
    fn a_bad_address_is_refused() {
        let result = compose("ana@x.com", &outgoing("não é endereço", "Oi"), None, brasilia());

        assert!(matches!(result, Err(Error::Compose(_))));
    }
}
