//! The IMAP mailbox: one connection for the calls, opened on first use and again when it drops, and a second one
//! that waits in IDLE.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use imap::types::{Flag, UnsolicitedResponse};
use pmail_core::sync::{Batch, RemoteFolder};

use crate::folders::{self, Listed};
use crate::net::{self, Wire};
use crate::{Auth, Error, Server, sync};

pub(crate) type Session = imap::Session<Wire>;

/// Opens the stream under a session, and says whether the greeting was already read.
type Connector = Box<dyn Fn() -> Result<(Wire, bool), Error> + Send + Sync>;

/// What the server can do beyond `IMAP4rev1`, as far as this crate cares.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "one flag per capability")]
pub(crate) struct Caps {
    pub condstore: bool,
    pub idle: bool,
    pub moves: bool,
    pub uidplus: bool,
    pub list_status: bool,
    pub special_use: bool,
    /// `X-GM-EXT-1`: the server is Gmail.
    pub gmail: bool,
}

impl Caps {
    fn of(caps: &imap::types::Capabilities) -> Self {
        Self {
            condstore: caps.has_str("CONDSTORE") || caps.has_str("QRESYNC"),
            idle: caps.has_str("IDLE"),
            moves: caps.has_str("MOVE"),
            uidplus: caps.has_str("UIDPLUS"),
            list_status: caps.has_str("LIST-STATUS"),
            special_use: caps.has_str("SPECIAL-USE"),
            gmail: caps.has_str("X-GM-EXT-1"),
        }
    }
}

/// A mailbox open on a connection, and whether it was opened for changes (`SELECT`) or only to read (`EXAMINE`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Open {
    pub mailbox: String,
    pub writable: bool,
}

/// One connection and what is known of it.
#[derive(Default)]
struct Conn {
    session: Option<Session>,
    caps: Caps,
    open: Option<Open>,
}

/// A session and its state, as an operation gets them.
pub(crate) struct Link<'a> {
    pub session: &'a mut Session,
    pub caps: Caps,
    pub open: &'a mut Option<Open>,
}

impl Link<'_> {
    /// Opens `mailbox`, for changes when `writable`, unless it is open that way already.
    pub(crate) fn enter(&mut self, mailbox: &str, writable: bool) -> Result<(), Error> {
        if self
            .open
            .as_ref()
            .is_some_and(|o| o.mailbox == mailbox && (o.writable || !writable))
        {
            return Ok(());
        }
        *self.open = None;
        if writable {
            self.session.select(mailbox).map_err(imap_error)?;
        } else {
            self.session.examine(mailbox).map_err(imap_error)?;
        }
        *self.open = Some(Open {
            mailbox: mailbox.to_owned(),
            writable,
        });
        Ok(())
    }

    /// Opens `mailbox` to read it afresh, with its counts.
    pub(crate) fn examine(&mut self, mailbox: &str) -> Result<imap::types::Mailbox, Error> {
        *self.open = None;
        let opened = self.session.examine(mailbox).map_err(imap_error)?;
        *self.open = Some(Open {
            mailbox: mailbox.to_owned(),
            writable: false,
        });
        Ok(opened)
    }
}

/// The XOAUTH2 answer: the user and a fresh access token. A second challenge is the server's error report, which is
/// answered empty so the server ends the exchange with its refusal.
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

/// An IMAP account on any server. Calls take turns on one connection, opened on first use and opened again when it
/// drops; [`Imap::idle`] waits on a second one.
pub struct Imap {
    auth: Auth,
    connector: Connector,
    main: Mutex<Conn>,
    idler: Mutex<Conn>,
}

impl Imap {
    /// The account at `server`, signing in with `auth`. Nothing is opened until the first call.
    #[must_use]
    pub fn new(server: Server, auth: Auth) -> Self {
        Self::over(auth, Box::new(move || net::connect(&server)))
    }

    /// The account over streams `connector` opens.
    pub(crate) fn over(auth: Auth, connector: Connector) -> Self {
        Self {
            auth,
            connector,
            main: Mutex::new(Conn::default()),
            idler: Mutex::new(Conn::default()),
        }
    }

    fn open(&self) -> Result<(Session, Caps), Error> {
        let (wire, greeted) = (self.connector)()?;
        let mut client = imap::Client::new(wire);
        if !greeted {
            client.read_greeting().map_err(imap_error)?;
        }
        let mut session = match &self.auth {
            Auth::Password { user, password } => client.login(user, password).map_err(|(e, _)| refused(e))?,
            Auth::OAuth2 { user, token } => {
                let token = token().map_err(Error::Token)?;
                client
                    .authenticate("XOAUTH2", &XOAuth2 { user, token: &token })
                    .map_err(|(e, _)| refused(e))?
            }
        };
        let caps = Caps::of(&session.capabilities().map_err(imap_error)?);
        Ok((session, caps))
    }

    /// Runs `op` on a connection, opening it when needed. A connection that was open and turns out dropped is opened
    /// again once; one just opened is not retried, so a failing command never runs twice.
    fn on<T>(&self, conn: &Mutex<Conn>, mut op: impl FnMut(&mut Link<'_>) -> Result<T, Error>) -> Result<T, Error> {
        let mut conn = conn.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            let fresh = conn.session.is_none();
            if fresh {
                let (session, caps) = self.open()?;
                *conn = Conn {
                    session: Some(session),
                    caps,
                    open: None,
                };
            }
            let Conn { session, caps, open } = &mut *conn;
            let Some(session) = session.as_mut() else {
                return Err(Error::Network("sem conexão".into()));
            };
            let mut link = Link {
                session,
                caps: *caps,
                open,
            };
            match op(&mut link) {
                Err(Error::Network(e)) => {
                    *conn = Conn::default();
                    if fresh {
                        return Err(Error::Network(e));
                    }
                }
                done => return done,
            }
        }
    }

    fn with<T>(&self, op: impl FnMut(&mut Link<'_>) -> Result<T, Error>) -> Result<T, Error> {
        self.on(&self.main, op)
    }

    /// Signs in, the way the account settings test a server.
    ///
    /// # Errors
    /// Why the server refused or could not be reached.
    pub fn check(&self) -> Result<(), Error> {
        self.with(|_| Ok(()))
    }

    /// Whether the server is Gmail (`X-GM-EXT-1`), whose folders are labels over one store.
    ///
    /// # Errors
    /// Why the server could not be reached.
    pub fn is_gmail(&self) -> Result<bool, Error> {
        self.with(|link| Ok(link.caps.gmail))
    }

    /// Every folder, with its role and counts.
    ///
    /// # Errors
    /// Why the server could not answer.
    pub fn folders(&self) -> Result<Vec<RemoteFolder>, Error> {
        self.with(|link| {
            let listed = if link.caps.list_status {
                // An extended LIST names special uses only when asked to (RFC 6154), with the other return options.
                let items = if link.caps.special_use {
                    "(MESSAGES UNSEEN) SPECIAL-USE"
                } else {
                    "(MESSAGES UNSEEN)"
                };
                let names = link
                    .session
                    .list_status(Some(""), Some("\"*\""), items)
                    .map_err(imap_error)?;
                names
                    .iter()
                    .map(|(name, status)| {
                        let mut listed = listed(name);
                        if let Some(status) = status {
                            listed.total = status.exists;
                            listed.unread = status.unseen.unwrap_or(0);
                        }
                        listed
                    })
                    .collect()
            } else {
                let names = link.session.list(Some(""), Some("*")).map_err(imap_error)?;
                let mut all: Vec<Listed> = names.iter().map(listed).collect();
                for folder in all.iter_mut().filter(|l| folders::selectable(l)) {
                    let status = link
                        .session
                        .status(&folder.raw, "(MESSAGES UNSEEN)")
                        .map_err(imap_error)?;
                    folder.total = status.exists;
                    folder.unread = status.unseen.unwrap_or(0);
                }
                all
            };
            Ok(folders::folders(&listed))
        })
    }

    /// The changes to `folder` since `state`; with no state, the newest `window` messages, newest first. A batch
    /// brings at most 200 headers: with `more`, call again with the returned state.
    ///
    /// # Errors
    /// [`Error::Reset`] when the folder's `UIDVALIDITY` changed: wipe it and sync with no state. Else why the
    /// server could not answer.
    pub fn sync(&self, folder: &str, state: Option<&str>, window: u32) -> Result<Batch, Error> {
        self.with(|link| sync::sync(link, folder, state, window))
    }

    /// The `count` messages just below the oldest one `state` keeps, and the state lowered to them. Removals found
    /// on the way come along. A batch brings at most 200: with `more`, [`Imap::sync`] with the returned state
    /// brings the rest.
    ///
    /// # Errors
    /// As [`Imap::sync`].
    pub fn older(&self, folder: &str, state: &str, count: u32) -> Result<Batch, Error> {
        self.with(|link| sync::older(link, folder, state, count))
    }

    /// The whole message, without marking it read.
    ///
    /// # Errors
    /// [`Error::NotFound`] when it is gone, else why the server could not answer.
    pub fn raw(&self, folder: &str, uid: &str) -> Result<Vec<u8>, Error> {
        let uid = number(uid)?;
        self.with(|link| {
            link.enter(folder, false)?;
            let fetches = link
                .session
                .uid_fetch(uid.to_string(), "(UID BODY.PEEK[])")
                .map_err(imap_error)?;
            fetches
                .iter()
                .filter(|f| f.uid == Some(uid))
                .find_map(|f| f.body().map(<[u8]>::to_vec))
                .ok_or(Error::NotFound)
        })
    }

    /// The message's headers, without marking it read.
    ///
    /// # Errors
    /// As [`Imap::raw`].
    pub fn headers(&self, folder: &str, uid: &str) -> Result<Vec<u8>, Error> {
        let uid = number(uid)?;
        self.with(|link| {
            link.enter(folder, false)?;
            let fetches = link
                .session
                .uid_fetch(uid.to_string(), "(UID BODY.PEEK[HEADER])")
                .map_err(imap_error)?;
            fetches
                .iter()
                .filter(|f| f.uid == Some(uid))
                .find_map(|f| f.header().map(<[u8]>::to_vec))
                .ok_or(Error::NotFound)
        })
    }

    /// Marks messages read or unread and flagged or not; `None` leaves that flag alone.
    ///
    /// # Errors
    /// Why the server refused.
    pub fn flag(&self, folder: &str, uids: &[String], read: Option<bool>, flagged: Option<bool>) -> Result<(), Error> {
        let set = set(uids)?;
        self.with(|link| {
            link.enter(folder, true)?;
            for (on, flag) in [(read, "\\Seen"), (flagged, "\\Flagged")] {
                if let Some(on) = on {
                    let sign = if on { '+' } else { '-' };
                    link.session
                        .uid_store(&set, format!("{sign}FLAGS.SILENT ({flag})"))
                        .map_err(imap_error)?;
                }
            }
            Ok(())
        })
    }

    /// Moves messages into `target`, and answers their UIDs there, in order (`""` where the server did not say):
    /// `MOVE` when the server has it, else `COPY`, `\Deleted` and an expunge.
    ///
    /// # Errors
    /// Why the server refused.
    pub fn move_to(&self, folder: &str, uids: &[String], target: &str) -> Result<Vec<String>, Error> {
        let set = set(uids)?;
        let target = quote(target);
        let answer = self.with(|link| {
            link.enter(folder, true)?;
            if link.caps.moves {
                let (data, _) = link
                    .session
                    .run(format!("UID MOVE {set} {target}"))
                    .map_err(imap_error)?;
                return Ok(data);
            }
            let (data, _) = link
                .session
                .run(format!("UID COPY {set} {target}"))
                .map_err(imap_error)?;
            expunge(link, &set)?;
            Ok(data)
        })?;
        let copied = copy_uids(&answer);
        Ok(uids
            .iter()
            .map(|uid| {
                uid.parse::<u32>()
                    .ok()
                    .and_then(|uid| copied.iter().find(|(from, _)| *from == uid))
                    .map_or_else(String::new, |(_, to)| to.to_string())
            })
            .collect())
    }

    /// Deletes messages for good: `\Deleted` and an expunge of just them (of every deleted one without UIDPLUS).
    ///
    /// # Errors
    /// Why the server refused.
    pub fn delete(&self, folder: &str, uids: &[String]) -> Result<(), Error> {
        let set = set(uids)?;
        self.with(|link| {
            link.enter(folder, true)?;
            expunge(link, &set)
        })
    }

    /// Adds a message to `folder`, read when `seen`.
    ///
    /// # Errors
    /// Why the server refused.
    pub fn append(&self, folder: &str, raw: &[u8], seen: bool) -> Result<(), Error> {
        self.with(|link| {
            let mut append = link.session.append(folder, raw);
            if seen {
                append.flag(Flag::Seen);
            }
            append.finish().map(|_| ()).map_err(imap_error)
        })
    }

    /// A new folder under `parent` (none: at the top); its raw name.
    ///
    /// # Errors
    /// Why the server refused.
    pub fn create_folder(&self, parent: Option<&str>, name: &str) -> Result<String, Error> {
        let encoded = utf7_imap::encode_utf7_imap(name.to_owned());
        self.with(|link| {
            let raw = match parent {
                Some(parent) => format!("{parent}{}{encoded}", delimiter(link, parent)?),
                None => encoded.clone(),
            };
            link.session.create(&raw).map_err(imap_error)?;
            Ok(raw)
        })
    }

    /// Renames a folder where it is; its new raw name.
    ///
    /// # Errors
    /// Why the server refused.
    pub fn rename_folder(&self, folder: &str, name: &str) -> Result<String, Error> {
        let encoded = utf7_imap::encode_utf7_imap(name.to_owned());
        self.with(|link| {
            let delimiter = delimiter(link, folder)?;
            let to = match folder.rsplit_once(delimiter.as_str()).filter(|_| !delimiter.is_empty()) {
                Some((parent, _)) => format!("{parent}{delimiter}{encoded}"),
                None => encoded.clone(),
            };
            if link.open.as_ref().is_some_and(|o| o.mailbox == folder) {
                *link.open = None;
            }
            link.session.rename(folder, &to).map_err(imap_error)?;
            Ok(to)
        })
    }

    /// Deletes a folder.
    ///
    /// # Errors
    /// Why the server refused.
    pub fn delete_folder(&self, folder: &str) -> Result<(), Error> {
        self.with(|link| {
            if link.open.as_ref().is_some_and(|o| o.mailbox == folder) {
                link.session.close().map_err(imap_error)?;
                *link.open = None;
            }
            link.session.delete(folder).map_err(imap_error)
        })
    }

    /// Waits in IDLE on `folder`, on a connection of its own, until the server reports a change (true) or
    /// `timeout` passes (false). Re-arming is the caller's: call again. Without IDLE on the server, false at once.
    /// `opened` is called when the folder was opened for this wait, the first time or on a new connection: what
    /// reached it before is not reported.
    ///
    /// # Errors
    /// Why the server could not be reached.
    pub fn idle(&self, folder: &str, timeout: Duration, opened: &mut dyn FnMut()) -> Result<bool, Error> {
        if !self.with(|link| Ok(link.caps.idle))? {
            return Ok(false);
        }
        self.on(&self.idler, |link| {
            if link.open.as_ref().is_none_or(|o| o.mailbox != folder) {
                link.examine(folder)?;
                link.session.take_all_unsolicited().for_each(drop);
                opened();
            } else if link.session.take_all_unsolicited().any(|r| changed(&r)) {
                // Told of a change while ending the last wait.
                return Ok(true);
            }
            let mut handle = link.session.idle();
            handle.timeout(timeout).keepalive(false);
            let outcome = handle.wait_while(|r| !changed(&r)).map_err(imap_error)?;
            Ok(outcome == imap::extensions::idle::WaitOutcome::MailboxChanged)
        })
    }
}

/// Whether an unsolicited response tells of a change to the open mailbox.
fn changed(response: &UnsolicitedResponse) -> bool {
    matches!(
        response,
        UnsolicitedResponse::Exists(_)
            | UnsolicitedResponse::Expunge(_)
            | UnsolicitedResponse::Fetch { .. }
            | UnsolicitedResponse::Recent(_)
            | UnsolicitedResponse::Vanished { .. }
    )
}

/// `\Deleted` on `set`, then an expunge: of just `set` with UIDPLUS, of every deleted message without.
fn expunge(link: &mut Link<'_>, set: &str) -> Result<(), Error> {
    link.session
        .uid_store(set, "+FLAGS.SILENT (\\Deleted)")
        .map_err(imap_error)?;
    if link.caps.uidplus {
        link.session.uid_expunge(set).map_err(imap_error)?;
    } else {
        link.session.expunge().map_err(imap_error)?;
    }
    Ok(())
}

/// The hierarchy delimiter at `mailbox`; empty for a flat server.
fn delimiter(link: &mut Link<'_>, mailbox: &str) -> Result<String, Error> {
    let names = link.session.list(Some(""), Some(&quote(mailbox))).map_err(imap_error)?;
    Ok(names
        .iter()
        .find_map(|n| n.delimiter().map(str::to_owned))
        .unwrap_or_default())
}

fn listed(name: &imap::types::Name<'_>) -> Listed {
    Listed {
        raw: name.name().to_owned(),
        delimiter: name.delimiter().map(str::to_owned),
        marks: name.attributes().iter().filter_map(folders::mark).collect(),
        unread: 0,
        total: 0,
    }
}

/// The source and target UIDs a `COPYUID` response code pairs (RFC 4315), wherever it sits in the answer.
fn copy_uids(answer: &[u8]) -> Vec<(u32, u32)> {
    let text = String::from_utf8_lossy(answer);
    let upper = text.to_ascii_uppercase();
    let Some(at) = upper.find("[COPYUID ") else {
        return Vec::new();
    };
    let rest = &text[at + 9..];
    let rest = &rest[..rest.find(']').unwrap_or(rest.len())];
    let mut parts = rest.split_whitespace().skip(1);
    let (Some(from), Some(to)) = (parts.next(), parts.next()) else {
        return Vec::new();
    };
    expand(from).into_iter().zip(expand(to)).collect()
}

/// A sequence set's numbers, in the order it writes them (`3:1` counts down).
fn expand(set: &str) -> Vec<u32> {
    set.split(',')
        .flat_map(|part| {
            let (a, b) = part.split_once(':').unwrap_or((part, part));
            match (a.parse::<u32>(), b.parse::<u32>()) {
                (Ok(a), Ok(b)) if a <= b => (a..=b).collect::<Vec<_>>(),
                (Ok(a), Ok(b)) => (b..=a).rev().collect(),
                _ => Vec::new(),
            }
        })
        .collect()
}

fn number(uid: &str) -> Result<u32, Error> {
    uid.parse().map_err(|_| Error::NotFound)
}

/// The UIDs as one set for a command.
fn set(uids: &[String]) -> Result<String, Error> {
    if uids.is_empty() {
        return Err(Error::NotFound);
    }
    let numbers = uids.iter().map(|u| number(u)).collect::<Result<Vec<_>, _>>()?;
    Ok(numbers.into_iter().collect::<crate::uids::Uids>().to_string())
}

/// A mailbox name as an IMAP quoted string.
pub(crate) fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A dropped connection is [`Error::Network`], which the next call opens again; the server's refusal is
/// [`Error::Server`].
pub(crate) fn imap_error(error: imap::Error) -> Error {
    match error {
        imap::Error::Io(_) | imap::Error::ConnectionLost | imap::Error::Bye(_) => Error::Network(error.to_string()),
        imap::Error::No(no) => Error::Server(no.information),
        imap::Error::Bad(bad) => Error::Server(bad.information),
        error => Error::Server(error.to_string()),
    }
}

fn refused(error: imap::Error) -> Error {
    match error {
        imap::Error::No(no) => Error::Auth(no.information),
        imap::Error::Bad(bad) => Error::Auth(bad.information),
        error => imap_error(error),
    }
}

#[cfg(test)]
mod tests;
