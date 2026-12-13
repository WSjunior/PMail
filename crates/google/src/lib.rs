//! A Google account: signed in once in the browser (OAuth with PKCE, the code handed back to a loopback address),
//! then Gmail over IMAP and SMTP with XOAUTH2, and Google Calendar over its REST API.
//!
//! Gmail is reached as Thunderbird reaches it: IMAP for reading and organising, SMTP for sending (Gmail files what
//! it sends in Sent by itself). A message is found again by its `Message-ID`, which Gmail keeps across labels, so an
//! id survives archiving and moving.

mod account;
pub mod auth;
pub mod calendar;
pub mod gmail;
mod http;
pub mod mime;
pub mod oauth;
pub mod send;
pub mod store;

pub use account::{Google, SignIn};

/// Why a call failed. Its text reaches the window as it is, so it never carries a token.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(
        "este PMail foi compilado sem o client OAuth do Google: defina PMAIL_GOOGLE_CLIENT_ID e PMAIL_GOOGLE_CLIENT_SECRET ao compilar, ou ponha o JSON do client em {0}"
    )]
    NoClient(String),
    #[error("o login com o Google foi cancelado")]
    Cancelled,
    #[error("o acesso à conta Google não foi permitido")]
    Denied,
    #[error("o login com o Google não terminou: {0}")]
    SignIn(String),
    #[error("falta permitir {0} no login com o Google")]
    Scope(String),
    #[error("o acesso do PMail à conta Google expirou ou foi revogado: entre de novo em Configurações do servidor")]
    Revoked,
    #[error("rede: {0}")]
    Http(String),
    #[error("Gmail: {0}")]
    Imap(String),
    #[error("envio pelo Gmail: {0}")]
    Smtp(String),
    #[error("Google Agenda: {0}")]
    Calendar(String),
    #[error("chaveiro do sistema: {0}")]
    Keyring(String),
    #[error("conta Google: {0}")]
    Config(String),
    #[error("a mensagem não está mais no Gmail")]
    NotFound,
}
