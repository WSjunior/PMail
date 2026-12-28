//! The address books, as Thunderbird keeps them in `abook.sqlite` (the personal book) and `history.sqlite` (the
//! addresses collected when sending), plus the books a server syncs: `CardDAV` for Google and the Exchange Contacts
//! folder. A contact changed or deleted here waits marked (`dirty`, `deleted`) until the sync pushes it.

use pmail_core::{Contact, ContactBatch, ContactChange};
use rusqlite::{Connection, OptionalExtension as _, Row, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::{Error, Store, now};

/// Thunderbird's names for the two local books.
pub const PERSONAL: &str = "Catálogo pessoal";
pub const COLLECTED: &str = "Endereços coletados";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BookKind {
    Personal,
    Collected,
    CardDav,
    /// Read-only: Thunderbird does not write Exchange contacts either.
    Exchange,
}

impl BookKind {
    const fn key(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Collected => "collected",
            Self::CardDav => "carddav",
            Self::Exchange => "exchange",
        }
    }

    fn from_key(key: &str) -> Self {
        match key {
            "collected" => Self::Collected,
            "carddav" => Self::CardDav,
            "exchange" => Self::Exchange,
            _ => Self::Personal,
        }
    }

    /// Whether a contact changed here goes to a server.
    const fn remote(self) -> bool {
        matches!(self, Self::CardDav | Self::Exchange)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    pub id: i64,
    pub account_id: Option<i64>,
    pub kind: BookKind,
    pub name: String,
    pub url: String,
    pub sync_state: Option<String>,
    /// Why the last sync failed; empty when it did not.
    pub error: String,
}

impl Book {
    #[must_use]
    pub const fn writable(&self) -> bool {
        !matches!(self.kind, BookKind::Exchange)
    }
}

/// A contact as kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredContact {
    pub id: i64,
    pub book_id: i64,
    pub contact: Contact,
    pub remote_id: String,
    pub etag: String,
    pub popularity: i64,
    /// Moves with every write: what [`Store::contact_pushed`] and [`Store::contact_purged`] check the contact against.
    pub revision: i64,
}

/// One suggestion for an address being typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub name: String,
    pub email: String,
}

impl Completion {
    /// `Name <address>`, the name quoted when it needs to be, or the address alone.
    #[must_use]
    pub fn line(&self) -> String {
        pmail_core::mail::line(&self.name, &self.email)
    }
}

/// Makes the personal and collected books when the profile has none.
///
/// # Errors
/// When the database cannot be written.
pub fn ensure_local_books(db: &Connection) -> Result<(), Error> {
    for (kind, name) in [(BookKind::Personal, PERSONAL), (BookKind::Collected, COLLECTED)] {
        let found: Option<i64> = db
            .query_row(
                "SELECT id FROM books WHERE kind = ?1 AND account_id IS NULL",
                [kind.key()],
                |r| r.get(0),
            )
            .optional()?;
        if found.is_none() {
            db.execute(
                "INSERT INTO books (kind, name) VALUES (?1, ?2)",
                params![kind.key(), name],
            )?;
        }
    }
    Ok(())
}

fn book(r: &Row<'_>) -> rusqlite::Result<Book> {
    let kind: String = r.get(2)?;
    Ok(Book {
        id: r.get(0)?,
        account_id: r.get(1)?,
        kind: BookKind::from_key(&kind),
        name: r.get(3)?,
        url: r.get(4)?,
        sync_state: r.get(5)?,
        error: r.get(6)?,
    })
}

/// A contact's columns, from `contacts c`.
const CONTACT: &str = "c.id, c.book_id, c.uid, c.remote_id, c.etag, c.name, c.first, c.last, c.nickname, \
     c.organization, c.title, c.address, c.birthday, c.notes, c.phones, c.popularity, c.revision";

fn contact(r: &Row<'_>) -> rusqlite::Result<StoredContact> {
    let phones: String = r.get(14)?;
    Ok(StoredContact {
        id: r.get(0)?,
        book_id: r.get(1)?,
        remote_id: r.get(3)?,
        etag: r.get(4)?,
        popularity: r.get(15)?,
        revision: r.get(16)?,
        contact: Contact {
            uid: r.get(2)?,
            name: r.get(5)?,
            first: r.get(6)?,
            last: r.get(7)?,
            nickname: r.get(8)?,
            organization: r.get(9)?,
            title: r.get(10)?,
            address: r.get(11)?,
            birthday: r.get(12)?,
            notes: r.get(13)?,
            phones: serde_json::from_str(&phones).unwrap_or_default(),
            emails: Vec::new(),
        },
    })
}

/// Contacts with their addresses, in one query: `sql` selects [`CONTACT`] and then `e.email`, from `contacts c` left
/// joined with `contact_emails e`, each contact's rows together and in the addresses' order.
fn gathered(db: &Connection, sql: &str, args: impl rusqlite::Params) -> rusqlite::Result<Vec<StoredContact>> {
    let mut q = db.prepare(sql)?;
    let mut rows = q.query(args)?;
    let mut out: Vec<StoredContact> = Vec::new();
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        if out.last().is_none_or(|c| c.id != id) {
            out.push(contact(row)?);
        }
        if let (Some(email), Some(last)) = (row.get::<_, Option<String>>(17)?, out.last_mut()) {
            last.contact.emails.push(email);
        }
    }
    Ok(out)
}

/// A random UID for a contact made here.
fn fresh_uid() -> Result<String, Error> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| Error::Key(e.to_string()))?;
    let hex = bytes.iter().fold(String::with_capacity(32), |mut hex, b| {
        let _ = std::fmt::Write::write_fmt(&mut hex, format_args!("{b:02x}"));
        hex
    });
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

/// Writes a contact's fields and addresses; its id.
fn write(
    tx: &Transaction<'_>,
    book_id: i64,
    id: Option<i64>,
    c: &Contact,
    remote: (&str, &str),
    dirty: bool,
) -> Result<i64, Error> {
    let phones = serde_json::to_string(&c.phones).map_err(|e| Error::Data(e.to_string()))?;
    let name = c.shown_name();
    let id = match id {
        Some(id) => {
            tx.execute(
                "UPDATE contacts SET uid = ?2, remote_id = ?3, etag = ?4, name = ?5, first = ?6, last = ?7,
                 nickname = ?8, organization = ?9, title = ?10, address = ?11, birthday = ?12, notes = ?13,
                 phones = ?14, dirty = ?15, modified = ?16, revision = revision + 1 WHERE id = ?1",
                params![
                    id,
                    c.uid,
                    remote.0,
                    remote.1,
                    name,
                    c.first,
                    c.last,
                    c.nickname,
                    c.organization,
                    c.title,
                    c.address,
                    c.birthday,
                    c.notes,
                    phones,
                    dirty,
                    now()
                ],
            )?;
            id
        }
        None => tx.query_row(
            "INSERT INTO contacts (book_id, uid, remote_id, etag, name, first, last, nickname, organization, title,
                 address, birthday, notes, phones, dirty, modified)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16) RETURNING id",
            params![
                book_id,
                c.uid,
                remote.0,
                remote.1,
                name,
                c.first,
                c.last,
                c.nickname,
                c.organization,
                c.title,
                c.address,
                c.birthday,
                c.notes,
                phones,
                dirty,
                now()
            ],
            |r| r.get(0),
        )?,
    };
    tx.execute("DELETE FROM contact_emails WHERE contact_id = ?1", [id])?;
    for (position, email) in c.emails.iter().filter(|e| !e.trim().is_empty()).enumerate() {
        tx.execute(
            "INSERT INTO contact_emails (contact_id, position, email) VALUES (?1, ?2, ?3)",
            params![id, i64::try_from(position).unwrap_or(i64::MAX), email.trim()],
        )?;
    }
    Ok(id)
}

/// Thunderbird's autocomplete score (`AbAutoCompleteSearch`): 101 for the exact nickname, 100 for a nickname, address
/// or name word that starts with what was typed, 0 for a match inside a word.
fn score(typed: &str, c: &Contact, email: &str) -> u8 {
    let typed = typed.to_lowercase();
    let nickname = c.nickname.to_lowercase();
    if !nickname.is_empty() && nickname == typed {
        return 101;
    }
    let starts_word = |text: &str| {
        text.to_lowercase()
            .split(|ch: char| !ch.is_alphanumeric())
            .any(|word| word.starts_with(&typed))
    };
    if nickname.starts_with(&typed)
        || email.to_lowercase().starts_with(&typed)
        || [&c.name, &c.first, &c.last].iter().any(|t| starts_word(t))
    {
        100
    } else {
        0
    }
}

fn first_and_last(name: &str) -> (String, String) {
    match name.trim().rsplit_once(' ') {
        Some((first, last)) => (first.trim().to_owned(), last.trim().to_owned()),
        None => (name.trim().to_owned(), String::new()),
    }
}

impl Store {
    /// Every address book: the two local ones first.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn books(&self) -> Result<Vec<Book>, Error> {
        let db = self.db();
        let mut q = db.prepare(
            "SELECT id, account_id, kind, name, url, sync_state, error FROM books
             ORDER BY account_id IS NOT NULL, account_id, id",
        )?;
        Ok(q.query_map([], book)?.collect::<Result<_, _>>()?)
    }

    /// The book an account syncs from this URL, made when missing; its id.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn ensure_book(&self, account_id: i64, kind: BookKind, name: &str, url: &str) -> Result<i64, Error> {
        let db = self.db();
        let found: Option<i64> = db
            .query_row(
                "SELECT id FROM books WHERE account_id = ?1 AND kind = ?2 AND url = ?3",
                params![account_id, kind.key(), url],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = found {
            db.execute("UPDATE books SET name = ?2 WHERE id = ?1", params![id, name])?;
            return Ok(id);
        }
        db.execute(
            "INSERT INTO books (account_id, kind, name, url) VALUES (?1, ?2, ?3, ?4)",
            params![account_id, kind.key(), name, url],
        )?;
        let id = db.last_insert_rowid();
        drop(db);
        self.changed();
        Ok(id)
    }

    /// One book.
    ///
    /// # Errors
    /// [`Error::Missing`] when there is none with that id.
    pub fn book(&self, id: i64) -> Result<Book, Error> {
        self.db()
            .query_row(
                "SELECT id, account_id, kind, name, url, sync_state, error FROM books WHERE id = ?1",
                [id],
                book,
            )
            .optional()?
            .ok_or_else(|| Error::Missing(format!("o catálogo {id}")))
    }

    /// Why a book's last sync failed, or empty.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn set_book_error(&self, id: i64, error: &str) -> Result<(), Error> {
        let changed = self.db().execute(
            "UPDATE books SET error = ?2 WHERE id = ?1 AND error IS NOT ?2",
            params![id, error],
        )?;
        if changed > 0 {
            self.changed();
        }
        Ok(())
    }

    /// A book's contacts by name, those that match `filter` in a name or address when it is not empty.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn contacts(&self, book_id: Option<i64>, filter: &str) -> Result<Vec<StoredContact>, Error> {
        let like = format!("%{}%", filter.trim());
        Ok(gathered(
            &self.db(),
            &format!(
                "SELECT {CONTACT}, e.email FROM contacts c LEFT JOIN contact_emails e ON e.contact_id = c.id
                 WHERE c.deleted = 0 AND (?1 IS NULL OR c.book_id = ?1)
                 AND (?2 = '%%' OR c.name LIKE ?2 OR c.first LIKE ?2 OR c.last LIKE ?2 OR c.nickname LIKE ?2
                      OR c.organization LIKE ?2
                      OR EXISTS (SELECT 1 FROM contact_emails m WHERE m.contact_id = c.id AND m.email LIKE ?2))
                 ORDER BY c.name COLLATE NOCASE, c.id, e.position"
            ),
            params![book_id, like],
        )?)
    }

    /// One contact.
    ///
    /// # Errors
    /// [`Error::Missing`] when there is none with that id.
    pub fn contact(&self, id: i64) -> Result<StoredContact, Error> {
        gathered(
            &self.db(),
            &format!(
                "SELECT {CONTACT}, e.email FROM contacts c LEFT JOIN contact_emails e ON e.contact_id = c.id
                 WHERE c.id = ?1 ORDER BY e.position"
            ),
            [id],
        )?
        .pop()
        .ok_or_else(|| Error::Missing(format!("o contato {id}")))
    }

    /// Saves a contact made or edited here, in its book; its id. A server's book gets it on the next sync.
    ///
    /// # Errors
    /// When the book is read-only or the database cannot be written.
    pub fn save_contact(&self, book_id: i64, id: Option<i64>, c: &Contact) -> Result<i64, Error> {
        let book = self.book(book_id)?;
        if !book.writable() {
            return Err(Error::Data(format!("{} é só para leitura", book.name)));
        }
        let mut c = c.clone();
        let remote = match id {
            Some(id) => {
                let old = self.contact(id)?;
                if c.uid.is_empty() {
                    c.uid = old.contact.uid;
                }
                (old.remote_id, old.etag)
            }
            None => (String::new(), String::new()),
        };
        if c.uid.is_empty() {
            c.uid = fresh_uid()?;
        }
        let mut db = self.db();
        let tx = db.transaction()?;
        let id = write(&tx, book_id, id, &c, (&remote.0, &remote.1), book.kind.remote())?;
        tx.commit()?;
        drop(db);
        self.changed();
        Ok(id)
    }

    /// Deletes a contact; one a server holds is kept hidden until the sync deletes it there.
    ///
    /// # Errors
    /// When the book is read-only or the database cannot be written.
    pub fn delete_contact(&self, id: i64) -> Result<(), Error> {
        let c = self.contact(id)?;
        let book = self.book(c.book_id)?;
        if !book.writable() {
            return Err(Error::Data(format!("{} é só para leitura", book.name)));
        }
        if book.kind.remote() && !c.remote_id.is_empty() {
            self.db().execute(
                "UPDATE contacts SET deleted = 1, dirty = 1, revision = revision + 1 WHERE id = ?1",
                [id],
            )?;
        } else {
            self.db().execute("DELETE FROM contacts WHERE id = ?1", [id])?;
        }
        self.changed();
        Ok(())
    }

    /// What a server's book still has to receive: contacts changed here, and those deleted here.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn pending_contacts(&self, book_id: i64) -> Result<(Vec<StoredContact>, Vec<StoredContact>), Error> {
        let db = self.db();
        let changed = gathered(
            &db,
            &format!(
                "SELECT {CONTACT}, e.email FROM contacts c LEFT JOIN contact_emails e ON e.contact_id = c.id
                 WHERE c.book_id = ?1 AND c.dirty = 1 AND c.deleted = 0 ORDER BY c.id, e.position"
            ),
            [book_id],
        )?;
        let mut q = db.prepare(&format!(
            "SELECT {CONTACT} FROM contacts c WHERE c.book_id = ?1 AND c.dirty = 1 AND c.deleted = 1"
        ))?;
        let deleted: Vec<StoredContact> = q.query_map([book_id], contact)?.collect::<Result<_, _>>()?;
        Ok((changed, deleted))
    }

    /// A contact the server took, as it was at `revision`: its href and version there.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn contact_pushed(&self, id: i64, revision: i64, remote_id: &str, etag: &str) -> Result<(), Error> {
        // An edit made while the push was on its way keeps the contact dirty, now with the server's href and
        // version, so the next push sends it over what the server holds.
        self.db().execute(
            "UPDATE contacts SET remote_id = ?2, etag = ?3, dirty = CASE revision WHEN ?4 THEN 0 ELSE dirty END
             WHERE id = ?1",
            params![id, remote_id, etag, revision],
        )?;
        Ok(())
    }

    /// Forgets a contact the server deleted, as it was at `revision`.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn contact_purged(&self, id: i64, revision: i64) -> Result<(), Error> {
        let purged = self.db().execute(
            "DELETE FROM contacts WHERE id = ?1 AND revision = ?2",
            params![id, revision],
        )?;
        if purged > 0 {
            self.changed();
        }
        Ok(())
    }

    /// The hrefs and versions a book holds from its server.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn known_contacts(&self, book_id: i64) -> Result<Vec<(String, String)>, Error> {
        let db = self.db();
        let mut q = db.prepare("SELECT remote_id, etag FROM contacts WHERE book_id = ?1 AND remote_id != ''")?;
        Ok(q.query_map([book_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?)
    }

    /// Applies a server's changes to its book with the state they end at. A contact changed here and not yet pushed
    /// keeps the local version. The version moves only when a contact or the book's error changed.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn apply_contacts(&self, book_id: i64, batch: &ContactBatch) -> Result<(), Error> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let mut changes = 0;
        for change in &batch.changes {
            match change {
                ContactChange::Upsert(remote) => {
                    let found: Option<(i64, bool)> = tx
                        .query_row(
                            "SELECT id, dirty FROM contacts WHERE book_id = ?1 AND (remote_id = ?2 OR uid = ?3)
                             ORDER BY remote_id = ?2 DESC LIMIT 1",
                            params![book_id, remote.id, remote.contact.uid],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?;
                    if matches!(found, Some((_, true))) {
                        continue;
                    }
                    let mut c = remote.contact.clone();
                    if c.uid.is_empty() {
                        c.uid.clone_from(&remote.id);
                    }
                    write(
                        &tx,
                        book_id,
                        found.map(|(id, _)| id),
                        &c,
                        (&remote.id, &remote.etag),
                        false,
                    )?;
                    changes += 1;
                }
                ContactChange::Remove(remote_id) => {
                    changes += tx.execute(
                        "DELETE FROM contacts WHERE book_id = ?1 AND remote_id = ?2 AND dirty = 0",
                        params![book_id, remote_id],
                    )?;
                }
            }
        }
        tx.execute(
            "UPDATE books SET sync_state = ?2, synced = ?3 WHERE id = ?1",
            params![book_id, batch.state, now()],
        )?;
        changes += tx.execute("UPDATE books SET error = '' WHERE id = ?1 AND error != ''", [book_id])?;
        tx.commit()?;
        drop(db);
        if changes > 0 {
            self.changed();
        }
        Ok(())
    }

    /// Addresses for what is being typed in a recipient field, best first, in Thunderbird's order: score, then how
    /// often the person wrote to them, then the address itself matching, then the primary address, then by name.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn complete(&self, typed: &str, limit: usize) -> Result<Vec<Completion>, Error> {
        let typed = typed.trim();
        if typed.is_empty() {
            return Ok(Vec::new());
        }
        let like = format!("%{typed}%");
        let found = gathered(
            &self.db(),
            &format!(
                "SELECT {CONTACT}, e.email FROM (SELECT * FROM contacts c WHERE c.deleted = 0
                     AND (c.name LIKE ?1 OR c.first LIKE ?1 OR c.last LIKE ?1 OR c.nickname LIKE ?1
                          OR EXISTS (SELECT 1 FROM contact_emails m WHERE m.contact_id = c.id AND m.email LIKE ?1))
                     LIMIT 500) c
                 LEFT JOIN contact_emails e ON e.contact_id = c.id ORDER BY c.id, e.position"
            ),
            [&like],
        )?;
        let lower = typed.to_lowercase();
        let mut ranked = Vec::new();
        for c in found {
            for (position, email) in c.contact.emails.iter().enumerate() {
                let email_matches = email.to_lowercase().contains(&lower);
                let named = [&c.contact.name, &c.contact.first, &c.contact.last, &c.contact.nickname]
                    .iter()
                    .any(|t| t.to_lowercase().contains(&lower));
                if !email_matches && !named {
                    continue;
                }
                ranked.push((
                    score(typed, &c.contact, email),
                    c.popularity,
                    email_matches,
                    position,
                    Completion {
                        name: c.contact.name.clone(),
                        email: email.clone(),
                    },
                ));
            }
        }
        ranked.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then(b.1.cmp(&a.1))
                .then(b.2.cmp(&a.2))
                .then(a.3.cmp(&b.3))
                .then_with(|| a.4.name.to_lowercase().cmp(&b.4.name.to_lowercase()))
        });
        let mut seen = std::collections::HashSet::new();
        Ok(ranked
            .into_iter()
            .map(|r| r.4)
            .filter(|c| seen.insert(c.email.to_lowercase()))
            .take(limit)
            .collect())
    }

    /// What sending to an address does to the books, as Thunderbird's address collector: a known address gains a
    /// point of popularity (and a name if it had none), an unknown one goes to the collected addresses.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn collect(&self, name: &str, email: &str) -> Result<(), Error> {
        let email = email.trim();
        if email.is_empty() {
            return Ok(());
        }
        let mut db = self.db();
        let tx = db.transaction()?;
        let known: Vec<i64> = {
            let mut q = tx.prepare("SELECT contact_id FROM contact_emails WHERE email = ?1")?;
            q.query_map([email], |r| r.get(0))?.collect::<Result<_, _>>()?
        };
        if known.is_empty() {
            let book: i64 = tx.query_row(
                "SELECT id FROM books WHERE kind = 'collected' AND account_id IS NULL",
                [],
                |r| r.get(0),
            )?;
            let (first, last) = first_and_last(name);
            let c = Contact {
                uid: fresh_uid()?,
                name: name.trim().to_owned(),
                first,
                last,
                emails: vec![email.to_owned()],
                ..Contact::default()
            };
            let id = write(&tx, book, None, &c, ("", ""), false)?;
            tx.execute("UPDATE contacts SET popularity = 1 WHERE id = ?1", [id])?;
        } else {
            for id in known {
                tx.execute(
                    "UPDATE contacts SET popularity = popularity + 1,
                     name = CASE name WHEN '' THEN ?2 ELSE name END WHERE id = ?1",
                    params![id, name.trim()],
                )?;
            }
        }
        tx.commit()?;
        drop(db);
        self.changed();
        Ok(())
    }
}
