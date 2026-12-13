//! Sending through Gmail's SMTP server, `smtp.gmail.com:465` with XOAUTH2, as Thunderbird sends. Gmail keeps a
//! copy in Sent by itself.
//!
//! Gmail's SMTP does not answer a message for us the way Exchange's `ReplyToItem` does, so [`compose`] writes the
//! answer as Thunderbird writes it: the original's `Message-ID` in `In-Reply-To` and `References`, a reply quoting it
//! under "Em <data>, <nome> escreveu:", a reply to all adding its other recipients, and a forward heading it with its
//! fields and carrying its attachments.

use chrono::{DateTime, FixedOffset};
use lettre::Address;
use lettre::message::header::ContentType;
use lettre::message::{Attachment, Mailbox, Mailboxes, MessageBuilder, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::{SmtpTransport, Transport};
use mail_parser::{AddressList, Message as ParsedMessage, MessageParser};

use crate::Error;

/// Gmail's SMTP server, over TLS: lettre's relay connects to its submissions port.
pub const HOST: &str = "smtp.gmail.com";
pub const PORT: u16 = 465;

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
}

/// The message to send from `me` (an address, or `Name <address>`), answering `answers`' raw original; the original's date is written in `here`.
///
/// # Errors
/// [`Error::Smtp`] when an address does not parse.
pub fn compose(
    me: &str,
    outgoing: &Outgoing<'_>,
    answers: Option<(Respond, &[u8])>,
    here: FixedOffset,
) -> Result<lettre::Message, Error> {
    let from: Mailbox = me
        .parse()
        .map_err(|_| Error::Smtp(format!("endereço inválido: {me}")))?;
    let own = from.email.clone();
    let mut to = typed(outgoing.to)?;
    let mut cc = typed(outgoing.cc)?;
    let mut html = outgoing.html.to_owned();
    let mut files = Vec::new();
    let mut builder = lettre::Message::builder().from(from).subject(outgoing.subject);
    if let Some((how, raw)) = answers {
        let original = MessageParser::new()
            .parse(raw)
            .ok_or_else(|| Error::Smtp("não li a mensagem original".into()))?;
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
    built.map_err(|e| Error::Smtp(e.to_string()))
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
                .map_err(|e| Error::Smtp(e.to_string()))?;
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

/// Sends a composed message as `me`, with an access token.
///
/// # Errors
/// [`Error::Revoked`] when Gmail refuses the token, else [`Error::Smtp`].
pub fn deliver(me: &str, token: &str, message: &lettre::Message) -> Result<(), Error> {
    let transport = SmtpTransport::relay(HOST)
        .map_err(|e| Error::Smtp(e.to_string()))?
        .credentials(Credentials::new(me.to_owned(), token.to_owned()))
        .authentication(vec![Mechanism::Xoauth2])
        .build();
    transport.send(message).map(|_| ()).map_err(|e| {
        if e.status().is_some_and(|code| code.to_string() == "535") {
            Error::Revoked
        } else {
            Error::Smtp(e.to_string())
        }
    })
}

fn typed(list: &str) -> Result<Vec<Mailbox>, Error> {
    if list.trim().is_empty() {
        return Ok(Vec::new());
    }
    list.parse::<Mailboxes>()
        .map(|m| m.into_iter().collect())
        .map_err(|_| Error::Smtp(format!("endereço inválido: {list}")))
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
                (Some(name), Some(address)) => format!("{name} <{address}>"),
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

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
