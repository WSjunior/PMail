//! The accounts, each with its identity and server settings, as Thunderbird's account, identity and server prefs
//! hold them; one identity per account.

use rusqlite::{Connection, OptionalExtension as _, Row, params};
use serde::{Deserialize, Serialize};

use crate::logins::{GOOGLE_ORIGIN, host, origin};
use crate::{Error, Store, now};

/// The protocol an account speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Exchange,
    Google,
    Imap,
}

impl Kind {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Exchange => "exchange",
            Self::Google => "google",
            Self::Imap => "imap",
        }
    }

    fn from_key(key: &str) -> Result<Self, Error> {
        match key {
            "exchange" => Ok(Self::Exchange),
            "google" => Ok(Self::Google),
            "imap" => Ok(Self::Imap),
            other => Err(Error::Data(format!("tipo de conta {other}"))),
        }
    }
}

/// How a connection is protected, Thunderbird's "Segurança da conexão".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    Tls,
    StartTls,
    Plain,
}

/// One IMAP or SMTP server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
    pub security: Security,
    pub username: String,
    /// Signs in with `OAuth2` rather than a password.
    #[serde(default)]
    pub oauth: bool,
}

/// What the account connects to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Server {
    /// The password's login is `ews://<host>`.
    Exchange { url: String, username: String },
    /// Gmail over IMAP and SMTP and the Calendar and `CardDAV` APIs, all signed in with one OAuth refresh token kept as
    /// the `oauth://accounts.google.com` login.
    Google,
    /// The passwords' logins are `imap://<host>` and `smtp://<host>`.
    Imap { incoming: Endpoint, outgoing: Endpoint },
}

impl Server {
    #[must_use]
    pub const fn kind(&self) -> Kind {
        match self {
            Self::Exchange { .. } => Kind::Exchange,
            Self::Google => Kind::Google,
            Self::Imap { .. } => Kind::Imap,
        }
    }

    /// The logins an account of address `email` signs in with on this server, as `(origin, username)`, the first
    /// the incoming server's: `ews://<host of the URL>` with the sign-in user, `imap://<host>` and `smtp://<host>`
    /// with each server's user, or [`GOOGLE_ORIGIN`] with the address.
    #[must_use]
    pub fn logins(&self, email: &str) -> Vec<(String, String)> {
        match self {
            Self::Exchange { url, username } => vec![(origin("ews", host(url)), username.clone())],
            Self::Google => vec![(GOOGLE_ORIGIN.to_owned(), email.to_owned())],
            Self::Imap { incoming, outgoing } => vec![
                (origin("imap", &incoming.host), incoming.username.clone()),
                (origin("smtp", &outgoing.host), outgoing.username.clone()),
            ],
        }
    }
}

/// An account as kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[expect(clippy::struct_excessive_bools, reason = "each is one of Thunderbird's checkboxes")]
pub struct Account {
    pub id: i64,
    /// Thunderbird's "Nome da conta"; the sidebar shows it.
    pub name: String,
    pub position: i64,
    pub server: Server,
    pub full_name: String,
    pub email: String,
    pub reply_to: String,
    pub organization: String,
    pub signature: String,
    pub sign_replies: bool,
    pub sign_forwards: bool,
    /// "Verificar novas mensagens a cada N minutos".
    pub check_new: bool,
    pub check_minutes: u32,
    /// Deleting removes the message at once instead of moving it to the trash.
    pub delete_now: bool,
}

impl Account {
    #[must_use]
    pub const fn kind(&self) -> Kind {
        self.server.kind()
    }
}

/// An account to add: the rest takes Thunderbird's defaults.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewAccount {
    pub name: String,
    pub full_name: String,
    pub email: String,
    pub server: Server,
}

const COLUMNS: &str = "id, name, position, server, full_name, email, reply_to, organization, signature, \
     sign_replies, sign_forwards, check_new, check_minutes, delete_now, kind";

fn account(row: &Row<'_>) -> rusqlite::Result<(Account, String, String)> {
    let server: String = row.get(3)?;
    let kind: String = row.get(14)?;
    Ok((
        Account {
            id: row.get(0)?,
            name: row.get(1)?,
            position: row.get(2)?,
            server: Server::Google,
            full_name: row.get(4)?,
            email: row.get(5)?,
            reply_to: row.get(6)?,
            organization: row.get(7)?,
            signature: row.get(8)?,
            sign_replies: row.get(9)?,
            sign_forwards: row.get(10)?,
            check_new: row.get(11)?,
            check_minutes: row.get(12)?,
            delete_now: row.get(13)?,
        },
        server,
        kind,
    ))
}

fn finish((mut account, server, kind): (Account, String, String)) -> Result<Account, Error> {
    account.server = serde_json::from_str(&server).map_err(|e| Error::Data(e.to_string()))?;
    if account.server.kind() != Kind::from_key(&kind)? {
        return Err(Error::Data(format!("conta {} com servidor de outro tipo", account.id)));
    }
    Ok(account)
}

/// Inserts an account after the others; its id.
fn insert(db: &Connection, new: &NewAccount) -> Result<i64, Error> {
    let server = serde_json::to_string(&new.server).map_err(|e| Error::Data(e.to_string()))?;
    let position: i64 = db.query_row("SELECT COALESCE(MAX(position) + 1, 0) FROM accounts", [], |r| r.get(0))?;
    db.execute(
        "INSERT INTO accounts (kind, name, position, server, full_name, email, created)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            new.server.kind().key(),
            new.name,
            position,
            server,
            new.full_name,
            new.email,
            now()
        ],
    )?;
    Ok(db.last_insert_rowid())
}

/// Writes every field of an account but its position; how many rows changed.
fn write(db: &Connection, a: &Account) -> Result<usize, Error> {
    let server = serde_json::to_string(&a.server).map_err(|e| Error::Data(e.to_string()))?;
    Ok(db.execute(
        "UPDATE accounts SET kind = ?2, name = ?3, server = ?4, full_name = ?5, email = ?6, reply_to = ?7,
         organization = ?8, signature = ?9, sign_replies = ?10, sign_forwards = ?11, check_new = ?12,
         check_minutes = ?13, delete_now = ?14 WHERE id = ?1",
        params![
            a.id,
            a.kind().key(),
            a.name,
            server,
            a.full_name,
            a.email,
            a.reply_to,
            a.organization,
            a.signature,
            a.sign_replies,
            a.sign_forwards,
            a.check_new,
            a.check_minutes,
            a.delete_now
        ],
    )?)
}

impl Store {
    /// Every account, in the sidebar's order.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn accounts(&self) -> Result<Vec<Account>, Error> {
        let db = self.db();
        let mut query = db.prepare(&format!("SELECT {COLUMNS} FROM accounts ORDER BY position, id"))?;
        let rows = query.query_map([], account)?.collect::<Result<Vec<_>, _>>()?;
        rows.into_iter().map(finish).collect()
    }

    /// One account.
    ///
    /// # Errors
    /// [`Error::Missing`] when there is none with that id.
    pub fn account(&self, id: i64) -> Result<Account, Error> {
        let row = self
            .db()
            .query_row(&format!("SELECT {COLUMNS} FROM accounts WHERE id = ?1"), [id], account)
            .optional()?
            .ok_or_else(|| Error::Missing(format!("a conta {id}")))?;
        finish(row)
    }

    /// Adds an account after the others; its id.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn add_account(&self, new: &NewAccount) -> Result<i64, Error> {
        let id = insert(&self.db(), new)?;
        self.changed();
        Ok(id)
    }

    /// Adds an account after the others together with what it signs in with, in one transaction: either all of it is
    /// kept or none. `settle` sets what the account does not take its defaults for (its identity, its checks);
    /// `logins` are `(origin, username, password)`, each kept as [`Store::set_password`] keeps one.
    ///
    /// # Errors
    /// When a password cannot be sealed or the database cannot be written; nothing is kept then.
    pub fn add_account_with(
        &self,
        new: &NewAccount,
        settle: impl FnOnce(&mut Account),
        logins: &[(String, String, String)],
    ) -> Result<i64, Error> {
        let sealed = logins
            .iter()
            .map(|(origin, username, password)| Ok((origin, username, self.key.seal(password)?)))
            .collect::<Result<Vec<_>, Error>>()?;
        let mut db = self.db();
        let tx = db.transaction()?;
        let id = insert(&tx, new)?;
        let row = tx.query_row(&format!("SELECT {COLUMNS} FROM accounts WHERE id = ?1"), [id], account)?;
        let mut kept = finish(row)?;
        settle(&mut kept);
        write(&tx, &kept)?;
        for (origin, username, secret) in sealed {
            crate::logins::put(&tx, origin, origin, username, &secret)?;
        }
        tx.commit()?;
        drop(db);
        self.changed();
        Ok(id)
    }

    /// Writes every field of an account but its position.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn update_account(&self, a: &Account) -> Result<(), Error> {
        let changed = write(&self.db(), a)?;
        if changed == 0 {
            return Err(Error::Missing(format!("a conta {}", a.id)));
        }
        self.changed();
        Ok(())
    }

    /// Removes an account with its folders, messages and address books. Its logins are the caller's to forget,
    /// since another account may share them.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn remove_account(&self, id: i64) -> Result<(), Error> {
        self.db().execute("DELETE FROM accounts WHERE id = ?1", [id])?;
        self.changed();
        Ok(())
    }

    /// Puts the accounts in this order.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn order_accounts(&self, ids: &[i64]) -> Result<(), Error> {
        let mut db = self.db();
        let tx = db.transaction()?;
        for (position, id) in ids.iter().enumerate() {
            tx.execute(
                "UPDATE accounts SET position = ?2 WHERE id = ?1",
                params![id, i64::try_from(position).unwrap_or(i64::MAX)],
            )?;
        }
        tx.commit()?;
        drop(db);
        self.changed();
        Ok(())
    }
}
