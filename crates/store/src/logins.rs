//! Passwords and OAuth refresh tokens, keyed as Thunderbird's login manager keys them: an origin
//! (`ews://mail.example.com`, `imap://imap.example.com`, `smtp://smtp.example.com`, `oauth://accounts.google.com`),
//! a realm (the origin again, or an OAuth token's scopes) and the user name.

use rusqlite::{Connection, OptionalExtension as _, params};

use crate::{Error, Store, now};

/// Where Google's refresh token is kept: Thunderbird's origin for it.
pub const GOOGLE_ORIGIN: &str = "oauth://accounts.google.com";

/// The origin a server's password is kept under, as Thunderbird writes it: `ews://host`, `imap://host`,
/// `smtp://host`, the host in lower case.
#[must_use]
pub fn origin(scheme: &str, host: &str) -> String {
    format!("{scheme}://{}", host.trim().to_lowercase())
}

/// The host of an address like `https://mail.example.com:443/EWS/Exchange.asmx`.
#[must_use]
pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', ':']).next().unwrap_or(rest)
}

/// Keeps a sealed secret, replacing the one with the same origin, realm and user.
pub(crate) fn put(db: &Connection, origin: &str, realm: &str, username: &str, sealed: &[u8]) -> Result<(), Error> {
    db.execute(
        "INSERT INTO logins (origin, realm, username, secret, updated) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (origin, realm, username) DO UPDATE SET secret = excluded.secret, updated = excluded.updated",
        params![origin, realm, username, sealed, now()],
    )?;
    Ok(())
}

impl Store {
    /// Keeps a secret, replacing the one with the same origin, realm and user.
    ///
    /// # Errors
    /// When it cannot be sealed or written.
    pub fn set_login(&self, origin: &str, realm: &str, username: &str, secret: &str) -> Result<(), Error> {
        let sealed = self.key.seal(secret)?;
        put(&self.db(), origin, realm, username, &sealed)
    }

    /// The secret kept for the origin, realm and user.
    ///
    /// # Errors
    /// When it cannot be read or opened.
    pub fn login(&self, origin: &str, realm: &str, username: &str) -> Result<Option<String>, Error> {
        let sealed: Option<Vec<u8>> = self
            .db()
            .query_row(
                "SELECT secret FROM logins WHERE origin = ?1 AND realm = ?2 AND username = ?3",
                params![origin, realm, username],
                |r| r.get(0),
            )
            .optional()?;
        sealed.map(|s| self.key.open(&s)).transpose()
    }

    /// Keeps a server's password, its realm the origin again, as Thunderbird keeps one.
    ///
    /// # Errors
    /// When it cannot be sealed or written.
    pub fn set_password(&self, origin: &str, username: &str, password: &str) -> Result<(), Error> {
        self.set_login(origin, origin, username, password)
    }

    /// A server's password kept by [`Store::set_password`].
    ///
    /// # Errors
    /// When it cannot be read or opened.
    pub fn password(&self, origin: &str, username: &str) -> Result<Option<String>, Error> {
        self.login(origin, origin, username)
    }

    /// Forgets every secret of an origin and user, whatever its realm.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn remove_login(&self, origin: &str, username: &str) -> Result<(), Error> {
        self.db().execute(
            "DELETE FROM logins WHERE origin = ?1 AND username = ?2",
            params![origin, username],
        )?;
        Ok(())
    }
}
