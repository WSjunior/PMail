//! PMail's local store: one SQLite database, `pmail.db`, in PMail's profile folder, holding what Thunderbird spreads
//! over `prefs.js`, the `.msf` summaries, the mbox files, `logins.json` and the address books:
//!
//! - the accounts, each with its identity and server settings ([`accounts`]);
//! - the logins, passwords and OAuth refresh tokens, encrypted with a key kept beside the database, `key.bin`, as
//!   Thunderbird's `logins.json` is with `key4.db` ([`logins`]);
//! - every account's folders, the headers of its messages, the bodies already opened or prefetched, the sync state
//!   each folder resumes from, and a full-text index ([`mail`]);
//! - the alerts for new mail and what each one told ([`alerts`]);
//! - the address books and their contacts ([`contacts`]);
//! - the settings that are not an account's ([`Store::pref`]).
//!
//! Calls take turns on one connection; every write that belongs together runs in one transaction. The database runs
//! in WAL mode, so the window reads while a sync writes.

pub mod accounts;
pub mod activity;
pub mod alerts;
pub mod contacts;
mod crypto;
pub mod logins;
pub mod mail;
mod schema;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::{Connection, OptionalExtension as _, params};

pub use accounts::{Account, Endpoint, Kind, NewAccount, Security, Server};
pub use activity::Activity;
pub use alerts::{Alert, Delivery, NewAlert, Outcome, Record};
pub use contacts::{Book, BookKind, Completion, StoredContact};
pub use mail::{FolderRow, MessageRow, Opened, Query, Restart, StoredAttachment};

/// What went wrong, in words the window shows.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("banco local: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("não acessei {path}: {source}")]
    File { path: String, source: std::io::Error },
    #[error("a chave das senhas ({0}) está corrompida")]
    Key(String),
    #[error("não consegui abrir uma senha guardada; a chave mudou?")]
    Decrypt,
    #[error("dados inválidos no banco local: {0}")]
    Data(String),
    #[error("{0} não existe")]
    Missing(String),
}

/// The local store, shared by the window and the sync threads.
pub struct Store {
    db: Mutex<Connection>,
    key: crypto::Key,
    /// Bumped by every write the window shows: it reloads when this moves.
    version: AtomicU64,
}

impl Store {
    /// The store in `folder` (`pmail.db` and `key.bin`), made with its tables, the two local address books and a
    /// fresh key when they are missing.
    ///
    /// # Errors
    /// When the folder, the key or the database cannot be read or written.
    pub fn open(folder: &Path) -> Result<Self, Error> {
        std::fs::create_dir_all(folder).map_err(|source| Error::File {
            path: folder.display().to_string(),
            source,
        })?;
        let key = crypto::Key::load_or_create(&folder.join("key.bin"))?;
        let db = Connection::open(folder.join("pmail.db"))?;
        Self::with(db, key)
    }

    /// A store in memory with a fresh key, for tests.
    ///
    /// # Errors
    /// When SQLite cannot open.
    pub fn in_memory() -> Result<Self, Error> {
        Self::with(Connection::open_in_memory()?, crypto::Key::fresh()?)
    }

    fn with(db: Connection, key: crypto::Key) -> Result<Self, Error> {
        db.busy_timeout(std::time::Duration::from_secs(10))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "foreign_keys", "ON")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        schema::migrate(&db)?;
        contacts::ensure_local_books(&db)?;
        Ok(Self {
            db: Mutex::new(db),
            key,
            version: AtomicU64::new(0),
        })
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Moves with every change the window shows.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    fn changed(&self) {
        self.version.fetch_add(1, Ordering::AcqRel);
    }

    /// A setting that belongs to no account, as written.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn pref(&self, key: &str) -> Result<Option<String>, Error> {
        Ok(self
            .db()
            .query_row("SELECT value FROM prefs WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    /// Writes a setting that belongs to no account.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn set_pref(&self, key: &str, value: &str) -> Result<(), Error> {
        self.db().execute(
            "INSERT INTO prefs (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        self.changed();
        Ok(())
    }
}

/// PMail's profile folder: `$PMAIL_PROFILE`, else `pmail` under the user's data folder (`$XDG_DATA_HOME` or
/// `~/.local/share`; `%APPDATA%` on Windows).
#[must_use]
pub fn profile() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let data = if cfg!(windows) {
        var("APPDATA")
    } else {
        var("XDG_DATA_HOME").or_else(|| var("HOME").map(|home| home.join(".local").join("share")))
    };
    var("PMAIL_PROFILE").or_else(|| data.map(|data| data.join("pmail")))
}

/// Now, in Unix seconds.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}
