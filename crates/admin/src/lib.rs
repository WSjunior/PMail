//! Runs an on-premises Exchange organization and its Active Directory: distribution groups, mailboxes, mail contacts
//! and users, as an administrator does in the Exchange admin center and in Active Directory Users and Computers.
//!
//! Exchange is reached through its remote PowerShell: WinRM over HTTP, authenticated and encrypted with Kerberos
//! ([`kerberos`], [`winrm`]), carrying PowerShell remoting's messages ([`powershell`]). The directory is read and
//! changed over LDAPS ([`directory`]). [`detect`] finds both from a domain controller's address, and [`Admin`] is
//! what the app calls: every call blocks, so the app runs it off the UI thread.

mod admin;
pub mod detect;
pub mod directory;
pub mod dns;
pub mod exchange;
pub mod kerberos;
pub mod model;
pub mod password;
pub mod powershell;
pub mod value;
pub mod winrm;

use serde::{Deserialize, Serialize};

pub use admin::Admin;
pub use model::*;

/// Why a call failed. Its text reaches the app, so it never carries a credential.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The machine did not reach a server: no route, a refused port, a timeout.
    #[error("não consegui falar com {0}: {1}")]
    Network(String, String),
    #[error("o Kerberos recusou a entrada: {0}")]
    Kerberos(String),
    #[error("o servidor recusou o usuário ou a senha")]
    Refused,
    /// A server's answer this crate could not read.
    #[error("resposta inesperada do servidor: {0}")]
    Reply(String),
    /// Exchange refused or failed a command, in its own words.
    #[error("{0}")]
    Exchange(String),
    /// The remote PowerShell's shell expired on the server: a new one is opened.
    #[error("a sessão do PowerShell do Exchange expirou")]
    ShellGone,
    /// The directory refused or failed an operation, in its own words.
    #[error("{0}")]
    Directory(String),
    /// The domain controller showed another certificate than the one trusted.
    #[error(
        "o certificado do controlador de domínio mudou (esperado {expected}, recebido {found}); confira e detecte de novo"
    )]
    Certificate { expected: String, found: String },
    /// Something asked of the call that it does not do, said for the person.
    #[error("{0}")]
    Invalid(String),
}

impl Error {
    pub(crate) fn network(server: &str, error: impl std::fmt::Display) -> Self {
        Self::Network(server.to_owned(), error.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// rustls's *ring* provider, deprecated for lacking post-quantum key exchange; aws-lc-rs needs cmake and a C
/// toolchain at build, which the Windows cross-build avoids (as the other crates do).
#[expect(deprecated, reason = "the only provider that builds without a C toolchain")]
pub(crate) fn ring() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// Who signs in: the account's user name, without its domain, and its password.
#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    pub user: String,
    pub password: String,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Login")
            .field("user", &self.user)
            .finish_non_exhaustive()
    }
}

impl Login {
    /// The login of an Exchange account signed in as `username` (`DOMAIN\user`, `user@domain` or `user`).
    #[must_use]
    pub fn of(username: &str, password: &str) -> Self {
        Self {
            user: bare_user(username).to_owned(),
            password: password.to_owned(),
        }
    }
}

/// A user name without its domain: `DOMAIN\user` and `user@domain` are both `user`.
#[must_use]
pub fn bare_user(username: &str) -> &str {
    let name = username.trim();
    let name = name.rsplit_once('\\').map_or(name, |(_, user)| user);
    name.split_once('@').map_or(name, |(user, _)| user)
}

/// Where an organization is reached, as [`detect`] finds it and the account's settings keep it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// The domain controller's address, as typed: the directory (LDAPS) and the Kerberos KDC.
    pub controller: String,
    /// The controller's own name in the domain, which Exchange is told to use after the directory changed.
    pub controller_name: String,
    /// The domain's DNS name (`corp.example.com`); upper-cased, its Kerberos realm.
    pub domain: String,
    /// The domain's naming context (`DC=corp,DC=example,DC=com`).
    pub base: String,
    /// The Exchange server's name in the domain: its Kerberos service and the `Host` it answers to.
    pub exchange: String,
    /// Where its PowerShell is posted to: `http://<server>/PowerShell/`, or with an address when the name does not
    /// resolve from this machine.
    pub endpoint: String,
    /// The SHA-256 of the controller's certificate, trusted when Detectar found it; empty when the certificate is
    /// from a known authority.
    pub pin: String,
}

impl Config {
    /// The Kerberos realm: the domain upper-cased.
    #[must_use]
    pub fn realm(&self) -> String {
        self.domain.to_uppercase()
    }

    /// Whether the settings are complete enough to connect.
    #[must_use]
    pub fn ready(&self) -> bool {
        !self.controller.trim().is_empty()
            && !self.domain.trim().is_empty()
            && !self.base.trim().is_empty()
            && !self.exchange.trim().is_empty()
            && !self.endpoint.trim().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_user_name_loses_its_domain_either_way_it_is_written() {
        assert_eq!(
            [
                bare_user("CORP\\ana"),
                bare_user("ana@corp.example"),
                bare_user(" ana ")
            ],
            ["ana", "ana", "ana"]
        );
    }

    #[test]
    fn the_login_never_prints_its_password() {
        let login = Login::of("CORP\\ana", "segredo");
        assert!(!format!("{login:?}").contains("segredo"));
    }

    #[test]
    fn the_realm_is_the_domain_upper_cased() {
        let config = Config {
            domain: "corp.example.com".into(),
            ..Config::default()
        };
        assert_eq!(config.realm(), "CORP.EXAMPLE.COM");
    }
}
