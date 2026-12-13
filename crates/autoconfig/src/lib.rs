//! Finds a mail account's servers from its address, as Thunderbird's account setup does
//! (`mail/components/accountcreation` in comm-central).
//!
//! [`find`] asks, all at once: the provider's own autoconfig file, Thunderbird's ISP database, both again for the
//! domain the MX records point at, and Exchange Autodiscover. When none of them answers it guesses the usual host
//! names and probes them. Two things differ from Thunderbird: Autodiscover signs in with NTLM (through
//! `pmail-ews`) rather than Basic, trying the user names Windows servers commonly take; and the guess also knocks
//! on the usual EWS addresses.

mod autodiscover;
mod config;
mod dns;
mod domain;
mod find;
mod net;
mod probe;

pub use find::find;

/// How a connection to a server is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    /// TLS from the first byte (Thunderbird's `SSL`): IMAP on 993, SMTP on 465.
    Tls,
    /// A plain connection upgraded with `STARTTLS`: IMAP on 143, SMTP on 587.
    StartTls,
    /// No encryption, as a provider's configuration may say; the guess never offers it.
    Plain,
}

/// One server of an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
    pub security: Security,
    /// The user name to sign in with, the configuration's placeholders already filled in.
    pub username: String,
    /// The server takes only `OAuth2`: no password method is listed.
    pub oauth: bool,
}

/// Where a result came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Thunderbird's ISP database (`live.thunderbird.net`).
    Ispdb,
    /// The provider's own `config-v1.1.xml`.
    Isp,
    /// The ISP's file or the ISP database for the domain the MX records point at.
    Mx,
    /// Exchange Autodiscover.
    Autodiscover,
    /// Probing the usual host names.
    Guess,
    /// A rule built into PMail, as Thunderbird's own `isp/` folder.
    Builtin,
}

/// A way to set the account up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Exchange {
        ews_url: String,
        /// The user name the server took, `DOMAIN\user` when it needed the domain.
        username: String,
        display_name: String,
        source: Source,
    },
    Imap {
        incoming: Endpoint,
        outgoing: Endpoint,
        source: Source,
    },
    /// Gmail or Google Workspace: the app signs in with OAuth in the browser.
    Google,
}

/// Why nothing could be offered.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("endereço de e-mail inválido: {0}")]
    InvalidAddress(String),
    #[error("{0} só oferece POP3, e o PMail lê só IMAP")]
    PopOnly(String),
    #[error("nenhum servidor de e-mail encontrado para {0}")]
    NotFound(String),
}
