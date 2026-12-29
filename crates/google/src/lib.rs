//! A Google account's sign-in and calendar: signed in once in the browser (OAuth with PKCE, the code handed back to
//! a loopback address), its access tokens refreshed as they expire, and Google Calendar over its REST API.
//!
//! Gmail itself is reached by `pmail-imap` (IMAP and SMTP with XOAUTH2, on this crate's tokens), as Thunderbird
//! reaches it, and the contacts by `pmail-carddav`.

mod account;
pub mod auth;
pub mod calendar;
pub mod filters;
mod http;
pub mod oauth;

pub use account::SignIn;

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
    #[error("Google Agenda: {0}")]
    Calendar(String),
    #[error("Gmail: {0}")]
    Gmail(String),
    #[error("conta Google: {0}")]
    Config(String),
    #[error("o evento não está mais na Google Agenda")]
    NotFound,
}
