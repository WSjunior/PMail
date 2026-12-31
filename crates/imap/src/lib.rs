//! IMAP and SMTP for any server: sign-in with a password or OAuth, folders, incremental sync and IDLE.
//!
//! Modelled on Thunderbird's IMAP code: new headers come by `UID <highest+1>:*`, a folder whose `UIDVALIDITY`
//! changed is thrown away ([`Error::Reset`]), flag changes come by CONDSTORE's `CHANGEDSINCE` when the server has
//! it (else a `FLAGS` fetch of the kept range), removals by comparing the server's UIDs with the ones kept, and a
//! second connection waits in IDLE. Folder roles come from SPECIAL-USE (RFC 6154), or from common names when the
//! server has none. [`compose`] writes new messages, replies and forwards as Thunderbird writes them, and [`open`]
//! reads one for the reader.

mod client;
mod compose;
mod folders;
mod header;
mod net;
mod open;
mod smtp;
mod sync;
mod uids;

#[cfg(test)]
mod fake;

use std::fmt;

pub use client::Imap;
pub use compose::{Composed, Outgoing, Respond, compose};
pub use open::{Opened, attachment, open, origin};
pub use smtp::Smtp;

/// A mailbox's name as the server lists it (modified UTF-7), read whole: `Trabalho/Avisos`.
#[must_use]
pub fn decoded(mailbox: &str) -> String {
    utf7_imap::decode_utf7_imap(mailbox.to_owned())
}

/// How a connection is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    /// TLS from the first byte (IMAP on 993, SMTP on 465).
    Tls,
    /// Plain at first, then TLS through `STARTTLS` (IMAP on 143, SMTP on 587).
    StartTls,
    /// No encryption at all.
    Plain,
}

/// Where a server listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub host: String,
    pub port: u16,
    pub security: Security,
}

pub use pmail_core::TokenSource;

/// How to sign in. The `OAuth2` token source is called for a fresh access token at every connection.
#[derive(Clone)]
pub enum Auth {
    Password { user: String, password: String },
    OAuth2 { user: String, token: TokenSource },
}

impl Auth {
    /// The user it signs in as.
    #[must_use]
    pub fn user(&self) -> &str {
        match self {
            Self::Password { user, .. } | Self::OAuth2 { user, .. } => user,
        }
    }
}

/// Without the password or the token source.
impl fmt::Debug for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Password { user, .. } => f.debug_struct("Password").field("user", user).finish_non_exhaustive(),
            Self::OAuth2 { user, .. } => f.debug_struct("OAuth2").field("user", user).finish_non_exhaustive(),
        }
    }
}

/// Why a call failed. Its text reaches the window as it is, so it never carries a password or a token.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The connection could not be opened or dropped; the next call opens a new one.
    #[error("rede: {0}")]
    Network(String),
    #[error("o servidor recusou o login: {0}")]
    Auth(String),
    #[error("não consegui um token de acesso: {0}")]
    Token(String),
    /// The server answered NO or BAD.
    #[error("o servidor de e-mail respondeu: {0}")]
    Server(String),
    /// The folder's `UIDVALIDITY` changed: every message kept from it is stale. Wipe the folder and sync again
    /// with no state.
    #[error("a pasta mudou no servidor e será lida de novo")]
    Reset,
    /// A sync state this crate did not write.
    #[error("estado de sincronização inválido: {0}")]
    State(String),
    #[error("a mensagem não está mais no servidor")]
    NotFound,
    #[error("a mensagem não pôde ser montada: {0}")]
    Compose(String),
    #[error("envio: {0}")]
    Smtp(String),
}
