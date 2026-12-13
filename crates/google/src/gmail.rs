//! Gmail over IMAP, as Thunderbird reaches it: `imap.gmail.com:993` with XOAUTH2.
//!
//! Gmail's folders are labels over one store, `[Gmail]/All Mail` (its local name varies; it is found by its
//! `\All` use): archiving takes the `\Inbox` label off, moving into a folder adds that folder's label, and only the
//! trash and spam hold messages outside All Mail. A message is found again by its `Message-ID` through Gmail's own
//! search (`X-GM-RAW "rfc822msgid:…"`), so its id survives every label change; [`steps`] plans what each action
//! sends from where the message sits.

use std::collections::HashSet;
use std::net::TcpStream;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, FixedOffset, Local, TimeZone};
use imap::types::{Fetch, Flag};
use imap_proto::NameAttribute;
use pmail_core::{Attachment, Category, Message, Section, Sender};

use crate::Error;
use crate::auth::Auth;
use crate::mime::{self, Head};

/// Gmail's IMAP server, over TLS.
pub const HOST: &str = "imap.gmail.com";
pub const PORT: u16 = 993;

/// What a page of the list fetches of each message: enough of its start for the head and the preview, and its
/// structure for the attachment chip.
const SUMMARY: &str = "(UID FLAGS INTERNALDATE BODYSTRUCTURE BODY.PEEK[]<0.12000>)";

/// A mailbox's use, from its `LIST` attributes (RFC 6154).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Special {
    All,
    Sent,
    Trash,
    Junk,
    Drafts,
    Flagged,
    Important,
    NoSelect,
}

/// A mailbox as `LIST` names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    /// As the server writes it, in IMAP's modified UTF-7.
    pub raw: String,
    pub delimiter: Option<String>,
    pub specials: Vec<Special>,
}

/// The mailboxes Gmail gives a use, by their raw names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Boxes {
    pub all: String,
    pub sent: String,
    pub trash: String,
    pub junk: Option<String>,
}

/// One of the person's labels, a folder in the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    /// The mailbox's raw name, its id.
    pub raw: String,
    /// The last part of its path, decoded.
    pub name: String,
    /// 0 for a top label.
    pub depth: u32,
    /// False for a parent Gmail keeps only to hold its labels: it has no messages of its own.
    pub selectable: bool,
}

/// Gmail's mailboxes by their use, and the person's labels in `LIST` order.
///
/// # Errors
/// [`Error::Imap`] when there is no All Mail, Sent or Trash: the server is not Gmail.
pub fn sort(names: &[Name]) -> Result<(Boxes, Vec<Label>), Error> {
    let with = |special| {
        names
            .iter()
            .find(|n| n.specials.contains(&special))
            .map(|n| n.raw.clone())
    };
    let missing = |what: &str| Error::Imap(format!("o servidor não tem a pasta {what} do Gmail"));
    let boxes = Boxes {
        all: with(Special::All).ok_or_else(|| missing("Todos os e-mails"))?,
        sent: with(Special::Sent).ok_or_else(|| missing("Enviados"))?,
        trash: with(Special::Trash).ok_or_else(|| missing("Lixeira"))?,
        junk: with(Special::Junk),
    };
    let labels = names
        .iter()
        .filter(|n| {
            n.specials.iter().all(|s| *s == Special::NoSelect)
                && !n.raw.eq_ignore_ascii_case("INBOX")
                && !n.raw.starts_with("[Gmail]")
        })
        .map(|n| {
            let parts: Vec<&str> = n
                .delimiter
                .as_deref()
                .map_or_else(|| vec![n.raw.as_str()], |d| n.raw.split(d).collect());
            Label {
                raw: n.raw.clone(),
                name: utf7_imap::decode_utf7_imap(parts.last().copied().unwrap_or_default().to_owned()),
                depth: u32::try_from(parts.len().saturating_sub(1)).unwrap_or(0),
                selectable: !n.specials.contains(&Special::NoSelect),
            }
        })
        .collect();
    Ok((boxes, labels))
}

/// The sequence numbers of a mailbox's newest `limit` messages, and whether older ones are left.
#[must_use]
pub fn range(exists: u32, limit: u32) -> Option<(String, bool)> {
    (exists > 0 && limit > 0).then(|| {
        let first = exists.saturating_sub(limit) + 1;
        (format!("{first}:{exists}"), first > 1)
    })
}

/// The search that finds a message by its `Message-ID`.
#[must_use]
pub fn find(message_id: &str) -> String {
    format!("X-GM-RAW \"rfc822msgid:{}\"", quoted(message_id))
}

fn quoted(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// What a toolbar button or a shortcut does to a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Read,
    Unread,
    Flag,
    Unflag,
    Archive,
    Trash,
    /// Gone at once, through the trash: Gmail only forgets a message expunged there.
    Delete,
    ToInbox,
    ToSent,
    /// Into a label, by its raw name.
    Move(String),
}

/// Where a found message sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Box_ {
    /// All Mail: every message outside the trash and spam.
    All,
    Trash,
    Junk,
    /// A mailbox known by a uid id.
    Other,
}

/// One IMAP command an action sends, on the message where it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// `UID STORE` with this change.
    Store(String),
    /// `UID MOVE` into this mailbox.
    Move(String),
    /// Find the message again, in the mailbox it was just moved into.
    Find,
    /// `UID EXPUNGE`.
    Expunge,
}

/// The commands that do `act` to a message found in `at`.
#[must_use]
pub fn steps(act: &Act, at: Box_, boxes: &Boxes) -> Vec<Step> {
    let store = |change: &str| Step::Store(change.to_owned());
    let in_store = matches!(at, Box_::All | Box_::Other);
    match act {
        Act::Read => vec![store("+FLAGS (\\Seen)")],
        Act::Unread => vec![store("-FLAGS (\\Seen)")],
        Act::Flag => vec![store("+FLAGS (\\Flagged)")],
        Act::Unflag => vec![store("-FLAGS (\\Flagged)")],
        Act::Archive if in_store => vec![store("-X-GM-LABELS (\\Inbox)")],
        Act::Archive => vec![Step::Move(boxes.all.clone())],
        Act::Trash if at == Box_::Trash => Vec::new(),
        Act::Trash => vec![Step::Move(boxes.trash.clone())],
        Act::Delete if at == Box_::Trash => vec![store("+FLAGS (\\Deleted)"), Step::Expunge],
        Act::Delete => vec![
            Step::Move(boxes.trash.clone()),
            Step::Find,
            store("+FLAGS (\\Deleted)"),
            Step::Expunge,
        ],
        Act::ToInbox if in_store => vec![store("+X-GM-LABELS (\\Inbox)")],
        Act::ToInbox => vec![Step::Move("INBOX".into())],
        Act::ToSent if in_store => vec![store("+X-GM-LABELS (\\Sent)")],
        Act::ToSent => vec![Step::Move(boxes.sent.clone())],
        Act::Move(label) if in_store => vec![
            Step::Store(format!("+X-GM-LABELS (\"{}\")", quoted(label))),
            store("-X-GM-LABELS (\\Inbox)"),
        ],
        Act::Move(label) => vec![Step::Move(label.clone())],
    }
}

/// A message as a page of the list fetched it.
pub struct Listed {
    pub uid: u32,
    /// The mailbox it was listed in.
    pub mailbox: String,
    pub head: Head,
    pub seen: bool,
    pub flagged: bool,
    pub received: Option<DateTime<FixedOffset>>,
    /// The first attachment's name and size.
    pub attachment: Option<(String, String)>,
}

/// The separator inside the ids this module makes up: no `Message-ID` or file name has it.
const SEP: char = '\u{1f}';

/// The list's message, in `account`, its arrival written against `now`.
#[must_use]
pub fn message<Tz: TimeZone>(listed: Listed, account: &str, now: &DateTime<Tz>) -> Message
where
    Tz::Offset: std::fmt::Display,
{
    let id = listed
        .head
        .message_id
        .clone()
        .unwrap_or_else(|| format!("uid:{}{SEP}{}", listed.mailbox, listed.uid));
    let stamp = listed.received.map_or_else(pmail_core::mail::Stamp::default, |at| {
        pmail_core::mail::stamp(&at.to_rfc3339(), now)
    });
    let section = match stamp.day.as_str() {
        "today" => Section::Today,
        "yesterday" => Section::Yesterday,
        _ => Section::Earlier,
    };
    let Head {
        from_name,
        from_address,
        subject,
        preview,
        reply_to,
        to,
        ..
    } = listed.head;
    // As Thunderbird answers: the Reply-To when there is one, and a message the account sent goes back to its
    // recipients rather than to the account itself.
    let reply_to = if from_address.eq_ignore_ascii_case(account) {
        to
    } else {
        reply_to
    };
    Message {
        attachment: listed.attachment.map(|(name, size)| Attachment {
            id: format!("{id}{SEP}{name}"),
            name,
            size,
        }),
        id,
        from: Sender {
            name: if from_name.is_empty() {
                from_address.clone()
            } else {
                from_name
            },
            address: from_address,
        },
        account: account.to_owned(),
        subject,
        preview,
        body: String::new(),
        time: stamp.time,
        date: stamp.date,
        received: listed.received.map_or(0, |at| at.timestamp()),
        section,
        category: Category::Primary,
        group: None,
        unread: !listed.seen,
        vip: false,
        flagged: listed.flagged,
        summary: None,
        replies: Vec::new(),
        reply_to,
    }
}

/// An attachment id's message id and file name.
#[must_use]
pub fn attachment_id(id: &str) -> Option<(&str, &str)> {
    id.rsplit_once(SEP)
}

/// Which of Gmail's stores a mailbox is.
#[must_use]
pub fn place_of(mailbox: &str, boxes: &Boxes) -> Box_ {
    if mailbox == boxes.all {
        Box_::All
    } else if mailbox == boxes.trash {
        Box_::Trash
    } else if boxes.junk.as_deref() == Some(mailbox) {
        Box_::Junk
    } else {
        Box_::Other
    }
}

/// A message's place: its mailbox and uid there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub mailbox: String,
    pub uid: u32,
}

/// The place a uid id (a message without a `Message-ID`) names.
#[must_use]
pub fn uid_id(id: &str) -> Option<Found> {
    let (mailbox, uid) = id.strip_prefix("uid:")?.rsplit_once(SEP)?;
    Some(Found {
        mailbox: mailbox.to_owned(),
        uid: uid.parse().ok()?,
    })
}

/// Which mailbox a page of the list reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Where {
    Inbox,
    Sent,
    /// All Mail without the inbox.
    Archive,
    Trash,
    /// A label, by its raw name.
    Label(String),
}

type Tls = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;
type Session = imap::Session<Tls>;

/// The XOAUTH2 answer IMAP and SMTP take: the address and a fresh access token. A second challenge is Gmail's error
/// report, which is answered empty so the server ends the exchange with its refusal.
struct XOAuth2<'a> {
    user: &'a str,
    token: &'a str,
}

impl imap::Authenticator for XOAuth2<'_> {
    type Response = String;

    fn process(&self, challenge: &[u8]) -> Self::Response {
        if challenge.is_empty() {
            format!("user={}\x01auth=Bearer {}\x01\x01", self.user, self.token)
        } else {
            String::new()
        }
    }
}

struct State {
    session: Option<Session>,
    boxes: Option<Boxes>,
}

/// A Gmail mailbox over one IMAP connection, opened on the first call and opened again when it drops. Calls take
/// turns on it.
pub struct Gmail {
    email: String,
    auth: Arc<Auth>,
    state: Mutex<State>,
    /// The labels [`Gmail::labels`] last found unselectable: they list nothing.
    parents: Mutex<HashSet<String>>,
    /// The last message read whole, by id: a message's id names its content, so opening it and then saving its
    /// attachment or answering it reads it from Gmail once.
    last: Mutex<Option<(String, Vec<u8>)>>,
}

impl Gmail {
    #[must_use]
    pub fn new(email: String, auth: Arc<Auth>) -> Self {
        Self {
            email,
            auth,
            state: Mutex::new(State {
                session: None,
                boxes: None,
            }),
            parents: Mutex::new(HashSet::new()),
            last: Mutex::new(None),
        }
    }

    fn connect(&self) -> Result<Session, Error> {
        let token = self.auth.token()?;
        let tcp = TcpStream::connect((HOST, PORT)).map_err(|e| Error::Http(format!("{HOST}: {e}")))?;
        let timeout = Some(Duration::from_secs(60));
        tcp.set_read_timeout(timeout)
            .and_then(|()| tcp.set_write_timeout(timeout))
            .map_err(|e| Error::Http(e.to_string()))?;
        let name = rustls::pki_types::ServerName::try_from(HOST).map_err(|e| Error::Http(e.to_string()))?;
        let tls = rustls::ClientConnection::new(crate::http::tls()?, name).map_err(|e| Error::Http(e.to_string()))?;
        let mut client = imap::Client::new(rustls::StreamOwned::new(tls, tcp));
        client.read_greeting().map_err(|e| lost(&e))?;
        client
            .authenticate(
                "XOAUTH2",
                &XOAuth2 {
                    user: &self.email,
                    token: &token,
                },
            )
            .map_err(|(e, _)| match e {
                imap::Error::No(_) | imap::Error::Bad(_) => Error::Revoked,
                e => lost(&e),
            })
    }

    /// Runs `op` on the open connection with the mailboxes' uses; a connection that dropped is opened again once.
    fn with<T>(&self, op: impl Fn(&mut Session, &Boxes) -> Result<T, Error>) -> Result<T, Error> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for attempt in 0..2 {
            if state.session.is_none() {
                state.session = Some(self.connect()?);
            }
            let State { session, boxes } = &mut *state;
            let session = session.as_mut().ok_or_else(|| Error::Imap("sem conexão".into()))?;
            if boxes.is_none() {
                match names(session) {
                    Ok(names) => *boxes = Some(sort(&names)?.0),
                    Err(Error::Http(_)) if attempt == 0 => {
                        state.session = None;
                        continue;
                    }
                    Err(e) => return Err(e),
                }
            }
            let boxes = boxes.clone().unwrap_or_default();
            match op(session, &boxes) {
                Err(Error::Http(_)) if attempt == 0 => state.session = None,
                done => return done,
            }
        }
        Err(Error::Http("a conexão com o Gmail caiu".into()))
    }

    /// Signs in, the way the server settings test an account.
    ///
    /// # Errors
    /// Why Gmail refused or could not be reached.
    pub fn check(&self) -> Result<(), Error> {
        self.with(|_, _| Ok(()))
    }

    /// The person's labels, with how many unread messages each holds.
    ///
    /// # Errors
    /// Why Gmail could not answer.
    pub fn labels(&self) -> Result<Vec<(Label, u32)>, Error> {
        let labels = self.with(|session, _| {
            let labels = sort(&names(session)?)?.1;
            labels
                .into_iter()
                .map(|label| {
                    let unseen = if label.selectable {
                        session
                            .status(&label.raw, "(UNSEEN)")
                            .map_err(imap_error)?
                            .unseen
                            .unwrap_or(0)
                    } else {
                        0
                    };
                    Ok((label, unseen))
                })
                .collect::<Result<Vec<_>, Error>>()
        })?;
        *self.parents.lock().unwrap_or_else(PoisonError::into_inner) = labels
            .iter()
            .filter(|(label, _)| !label.selectable)
            .map(|(label, _)| label.raw.clone())
            .collect();
        Ok(labels)
    }

    /// The newest `limit` messages of a mailbox, newest first, and whether older ones are left.
    ///
    /// # Errors
    /// Why Gmail could not answer.
    pub fn list(&self, place: &Where, limit: u32) -> Result<(Vec<Message>, bool), Error> {
        if let Where::Label(raw) = place
            && self
                .parents
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(raw)
        {
            return Ok((Vec::new(), false));
        }
        let now = Local::now();
        let (listed, more) = self.with(|session, boxes| {
            let mailbox = match place {
                Where::Inbox => "INBOX".to_owned(),
                Where::Sent => boxes.sent.clone(),
                Where::Archive => boxes.all.clone(),
                Where::Trash => boxes.trash.clone(),
                Where::Label(raw) => raw.clone(),
            };
            let opened = session.examine(&mailbox).map_err(imap_error)?;
            let (fetches, more) = if *place == Where::Archive {
                let mut uids: Vec<u32> = session
                    .uid_search("X-GM-RAW \"-in:inbox\"")
                    .map_err(imap_error)?
                    .into_iter()
                    .collect();
                uids.sort_unstable();
                let start = uids.len().saturating_sub(limit as usize);
                let page = &uids[start..];
                if page.is_empty() {
                    return Ok((Vec::new(), false));
                }
                let set = page.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
                (session.uid_fetch(set, SUMMARY).map_err(imap_error)?, start > 0)
            } else {
                let Some((set, more)) = range(opened.exists, limit) else {
                    return Ok((Vec::new(), false));
                };
                (session.fetch(set, SUMMARY).map_err(imap_error)?, more)
            };
            let listed: Vec<Listed> = fetches.iter().map(|f| summary(f, &mailbox)).collect();
            Ok((listed, more))
        })?;
        let mut messages: Vec<Message> = listed.into_iter().map(|l| message(l, &self.email, &now)).collect();
        messages.sort_by_key(|m| std::cmp::Reverse(m.received));
        Ok((messages, more))
    }

    /// The whole message, as Gmail keeps it.
    ///
    /// # Errors
    /// [`Error::NotFound`] when it is gone, else why Gmail could not answer.
    pub fn raw(&self, id: &str) -> Result<Vec<u8>, Error> {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((kept, raw)) = last.as_ref()
            && kept == id
        {
            return Ok(raw.clone());
        }
        let raw = self.with(|session, boxes| {
            let found = locate(session, boxes, id)?;
            let fetches = session
                .uid_fetch(found.uid.to_string(), "BODY.PEEK[]")
                .map_err(imap_error)?;
            fetches
                .iter()
                .find_map(|f| f.body().map(<[u8]>::to_vec))
                .ok_or(Error::NotFound)
        })?;
        *last = Some((id.to_owned(), raw.clone()));
        Ok(raw)
    }

    /// Does `act` to the messages; their ids stay the same.
    ///
    /// # Errors
    /// Why Gmail refused the first one that failed.
    pub fn act(&self, act: &Act, ids: &[String]) -> Result<Vec<String>, Error> {
        self.with(|session, boxes| {
            for id in ids {
                let mut found = locate(session, boxes, id)?;
                for step in steps(act, place_of(&found.mailbox, boxes), boxes) {
                    let uid = found.uid.to_string();
                    match step {
                        Step::Store(change) => {
                            session.uid_store(&uid, change).map_err(imap_error)?;
                        }
                        Step::Move(to) => {
                            session.uid_mv(&uid, &to).map_err(imap_error)?;
                            found.mailbox = to;
                        }
                        Step::Find => found = locate_in(session, &found.mailbox, id)?.ok_or(Error::NotFound)?,
                        Step::Expunge => {
                            session.uid_expunge(&uid).map_err(imap_error)?;
                        }
                    }
                }
            }
            Ok(ids.to_vec())
        })
    }

    /// A new label under `parent` (none: a top one); its raw name.
    ///
    /// # Errors
    /// Why Gmail refused it.
    pub fn label_new(&self, parent: Option<&str>, name: &str) -> Result<String, Error> {
        let encoded = utf7_imap::encode_utf7_imap(name.to_owned());
        let raw = parent.map_or_else(|| encoded.clone(), |p| format!("{p}/{encoded}"));
        self.with(|session, _| session.create(&raw).map_err(imap_error))?;
        Ok(raw)
    }

    /// Renames a label, keeping it where it is.
    ///
    /// # Errors
    /// Why Gmail refused it.
    pub fn label_rename(&self, raw: &str, name: &str) -> Result<(), Error> {
        let encoded = utf7_imap::encode_utf7_imap(name.to_owned());
        let to = raw
            .rsplit_once('/')
            .map_or_else(|| encoded.clone(), |(parent, _)| format!("{parent}/{encoded}"));
        self.with(|session, _| session.rename(raw, &to).map_err(imap_error))
    }

    /// Deletes a label. Its messages stay in All Mail, as Gmail keeps them.
    ///
    /// # Errors
    /// Why Gmail refused it.
    pub fn label_delete(&self, raw: &str) -> Result<(), Error> {
        self.with(|session, _| session.delete(raw).map_err(imap_error))
    }
}

fn names(session: &mut Session) -> Result<Vec<Name>, Error> {
    let list = session.list(Some(""), Some("*")).map_err(imap_error)?;
    Ok(list
        .iter()
        .map(|n| Name {
            raw: n.name().to_owned(),
            delimiter: n.delimiter().map(str::to_owned),
            specials: n.attributes().iter().filter_map(special).collect(),
        })
        .collect())
}

fn special(attribute: &NameAttribute<'_>) -> Option<Special> {
    Some(match attribute {
        NameAttribute::All => Special::All,
        NameAttribute::Sent => Special::Sent,
        NameAttribute::Trash => Special::Trash,
        NameAttribute::Junk => Special::Junk,
        NameAttribute::Drafts => Special::Drafts,
        NameAttribute::Flagged => Special::Flagged,
        NameAttribute::NoSelect => Special::NoSelect,
        NameAttribute::Extension(name) if name.eq_ignore_ascii_case("\\Important") => Special::Important,
        _ => return None,
    })
}

fn summary(fetch: &Fetch<'_>, mailbox: &str) -> Listed {
    Listed {
        uid: fetch.uid.unwrap_or_default(),
        mailbox: mailbox.to_owned(),
        head: fetch.body().map_or_default(mime::head),
        seen: fetch.flags().contains(&Flag::Seen),
        flagged: fetch.flags().contains(&Flag::Flagged),
        received: fetch.internal_date(),
        attachment: fetch.bodystructure().and_then(mime::attachment),
    }
}

/// Where a message is: by its uid id, else searched for in All Mail, the trash and spam.
fn locate(session: &mut Session, boxes: &Boxes, id: &str) -> Result<Found, Error> {
    if let Some(found) = uid_id(id) {
        session.select(&found.mailbox).map_err(imap_error)?;
        return Ok(found);
    }
    for mailbox in [Some(&boxes.all), Some(&boxes.trash), boxes.junk.as_ref()]
        .into_iter()
        .flatten()
    {
        if let Some(found) = locate_in(session, mailbox, id)? {
            return Ok(found);
        }
    }
    Err(Error::NotFound)
}

fn locate_in(session: &mut Session, mailbox: &str, id: &str) -> Result<Option<Found>, Error> {
    session.select(mailbox).map_err(imap_error)?;
    let uids = session.uid_search(find(id)).map_err(imap_error)?;
    Ok(uids.into_iter().max().map(|uid| Found {
        mailbox: mailbox.to_owned(),
        uid,
    }))
}

/// A dropped connection is [`Error::Http`], which [`Gmail::with`] opens again; the server's refusal is
/// [`Error::Imap`].
fn lost(error: &imap::Error) -> Error {
    Error::Http(format!("Gmail: {error}"))
}

fn imap_error(error: imap::Error) -> Error {
    match error {
        imap::Error::Io(_) | imap::Error::ConnectionLost => lost(&error),
        imap::Error::No(no) => Error::Imap(no.information),
        imap::Error::Bad(bad) => Error::Imap(bad.information),
        error => Error::Imap(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;

    #[test]
    fn the_first_challenge_gets_the_address_and_the_token() {
        let answer = imap::Authenticator::process(
            &XOAuth2 {
                user: "ana@gmail.com",
                token: "ya29",
            },
            b"",
        );

        assert_eq!(answer, "user=ana@gmail.com\x01auth=Bearer ya29\x01\x01");
    }

    #[test]
    fn gmails_error_report_is_answered_empty() {
        let answer = imap::Authenticator::process(&XOAuth2 { user: "a", token: "t" }, b"{\"status\":\"400\"}");

        assert_eq!(answer, "");
    }

    #[test]
    fn a_dropped_connection_is_opened_again() {
        assert!(matches!(
            imap_error(imap::Error::Io(io::Error::from(io::ErrorKind::BrokenPipe))),
            Error::Http(_)
        ));
    }
}
