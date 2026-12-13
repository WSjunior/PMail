//! `CardDAV` address books (RFC 6352): discovery, incremental sync (RFC 6578) and write-back, as Thunderbird's
//! `CardDAV` client does them, blocking.
//!
//! Requests are built and answers read by pure functions (`body`, `xml`); [`Client`] sends them through a
//! transport, ureq over rustls in the app and a scripted fake in the tests.

mod body;
mod client;
mod http;
mod xml;

pub use client::Client;

/// How requests sign in.
#[derive(Clone)]
pub enum Auth {
    /// An OAuth access token, asked for before each request so a refreshed one is used.
    Bearer(pmail_core::TokenSource),
    Basic {
        user: String,
        password: String,
    },
}

/// An address book found by [`Client::discover`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookInfo {
    /// The collection's absolute URL.
    pub url: String,
    /// Its `displayname`, or the last part of its path when it has none.
    pub name: String,
}

/// What can go wrong; the text is shown to the person.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The password is wrong or the token no longer signs in: the person must sign in again.
    #[error("o servidor recusou o acesso aos contatos; entre na conta de novo")]
    Auth,
    /// The token was granted without the contacts scope: signing in again asks for it.
    #[error("falta a permissão para acessar os contatos; entre na conta de novo e autorize o acesso")]
    Scope,
    /// The `Auth::Bearer` callback failed.
    #[error("não foi possível obter o acesso à conta: {0}")]
    Token(String),
    /// The card changed on the server since its etag was read (HTTP 412).
    #[error("o contato foi alterado no servidor desde a última sincronização")]
    Conflict,
    /// The server refuses to change this address book.
    #[error("o servidor não permite alterar este catálogo de endereços")]
    Forbidden,
    #[error("nenhum catálogo de endereços foi encontrado nesse endereço")]
    NoBooks,
    #[error("endereço inválido: {0}")]
    Url(String),
    #[error("falha de conexão com o servidor de contatos: {0}")]
    Network(String),
    #[error("o servidor de contatos respondeu com erro (HTTP {0})")]
    Status(u16),
    #[error("o servidor de contatos mandou uma resposta ilegível: {0}")]
    Xml(String),
}

/// The OAuth scope Google's `CardDAV` needs.
pub const GOOGLE_SCOPE: &str = "https://www.googleapis.com/auth/carddav";

/// Google's `CardDAV` host: it takes vCard 3.0 only and wants `Depth: 1` on a `sync-collection` report.
pub const GOOGLE_HOST: &str = "www.googleapis.com";

/// The default address book of a Google account, `{email}` replaced by its address.
pub const GOOGLE_BOOK: &str = "https://www.googleapis.com/carddav/v1/principals/{email}/lists/default/";

/// The default address book of the Google account `email`.
#[must_use]
pub fn google_book(email: &str) -> String {
    GOOGLE_BOOK.replace("{email}", email)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_google_book_is_the_accounts_default_list() {
        assert_eq!(
            google_book("ana@example.com"),
            "https://www.googleapis.com/carddav/v1/principals/ana@example.com/lists/default/"
        );
    }
}
