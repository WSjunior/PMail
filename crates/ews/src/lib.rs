//! What PMail's EWS helper does, as a library its tests reach: the account file, the SOAP it sends and reads, the
//! NTLM-authenticated transport, and the [`client::Client`] the app reaches a mailbox through.

pub mod client;
pub mod config;
pub mod folders;
pub use pmail_core::html;
pub mod mail;
pub mod soap;
pub mod transport;

/// Why a command failed. Its text reaches the app, so it never carries a credential.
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
}

impl Error {
    /// The `kind` the JSON reply carries, so the app tells a missing account from a failing one.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Unconfigured(_) => "unconfigured",
            Self::Config(_) => "config",
            Self::Http(_) => "network",
            Self::Auth => "auth",
            Self::Server(_) => "server",
            Self::Xml(_) => "reply",
        }
    }
}
