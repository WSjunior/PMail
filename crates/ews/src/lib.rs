//! Exchange over EWS: the account file older versions kept, the SOAP sent and read, the NTLM-authenticated
//! transport, and the [`client::Client`] the app reaches a mailbox through.

pub mod client;
pub mod config;
pub mod contacts;
pub mod folders;
pub use pmail_core::html;
pub mod mail;
pub mod open;
pub mod phones;
pub mod rules;
pub mod soap;
pub mod sync;
pub mod transport;
pub mod watch;

/// Why a call failed. Its text reaches the app, so it never carries a credential.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// No account file: the app shows its sample inbox.
    #[error("nenhuma conta configurada em {0}")]
    Unconfigured(String),
    #[error("configuração: {0}")]
    Config(String),
    #[error("rede: {0}")]
    Http(String),
    #[error("o servidor recusou o usuário ou a senha")]
    Auth,
    #[error("Exchange: {0}")]
    Server(String),
    #[error("resposta inesperada do Exchange: {0}")]
    Xml(String),
    /// The sync state a folder resumed from is no longer valid: sync it again from the start.
    #[error("o Exchange não aceitou o ponto de sincronização; a pasta será lida de novo")]
    SyncState,
}

impl Error {
    /// A short name for the kind of failure, for logs, so a missing account is told from a failing one.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Unconfigured(_) => "unconfigured",
            Self::Config(_) => "config",
            Self::Http(_) => "network",
            Self::Auth => "auth",
            Self::Server(_) => "server",
            Self::Xml(_) => "reply",
            Self::SyncState => "sync-state",
        }
    }
}
