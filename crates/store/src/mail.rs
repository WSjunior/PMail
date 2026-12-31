//! Folders, message headers, the bodies already here and the full-text index: what Thunderbird keeps in its `.msf`
//! summaries, its offline mbox files and gloda. A server's [`Batch`] is applied whole in one transaction, with the
//! sync state it ends at, so an interrupted sync resumes where its last batch left off.

use std::collections::HashMap;

use pmail_core::sync::{Batch, Change, Header, RemoteFolder, Role};
use rusqlite::{OptionalExtension as _, Row, Transaction, params, params_from_iter};
use serde::{Deserialize, Serialize};

use crate::{Error, Store, now};

/// A folder as kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRow {
    pub id: i64,
    pub account_id: i64,
    pub remote_id: String,
    pub parent_id: Option<i64>,
    pub name: String,
    pub role: Option<Role>,
    /// 0 for a top folder.
    pub depth: u32,
    pub unread: u32,
    pub total: u32,
    pub sync_state: Option<String>,
    /// Older messages wait on the server, below the ones kept.
    pub older: bool,
}

/// A message's headers and state as kept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageRow {
    pub id: i64,
    pub folder_id: i64,
    pub account_id: i64,
    pub remote_id: String,
    pub message_id: String,
    pub from_name: String,
    pub from_address: String,
    pub to: String,
    pub cc: String,
    pub reply_to: String,
    pub subject: String,
    pub preview: String,
    pub received: i64,
    pub unread: bool,
    pub flagged: bool,
    pub has_attachment: bool,
    pub attachment_name: String,
    pub attachment_size: String,
    pub size: u64,
}

/// An attachment of a body kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredAttachment {
    pub id: String,
    pub name: String,
    pub size: String,
}

/// A message's page and what came with it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opened {
    pub html: String,
    pub to: String,
    pub cc: String,
    pub reply_to: String,
    pub attachments: Vec<StoredAttachment>,
    /// The start of the text, for a list that had none.
    pub preview: String,
    /// The body as plain text, for the search index.
    pub text: String,
}

/// Which messages a list shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Query {
    /// Every account's folder with this role, merged: the unified inbox, Sent, archive and trash.
    Role(Role),
    /// One account's folder with this role.
    AccountRole(i64, Role),
    Folder(i64),
}

/// How a folder's sync starts over when the server no longer takes its state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restart {
    /// The server's ids still name the same messages (an expired EWS `SyncState`): the messages that come back keep
    /// their row and body, and those that do not go once the fresh sync is complete.
    SameIds,
    /// The ids name other messages now (a new IMAP `UIDVALIDITY`): every message kept goes, with the first batch.
    NewIds,
}

/// Which folder state a batch's state may replace.
#[derive(Clone, Copy)]
enum Over<'a> {
    Any,
    /// Only this one (none: a folder never synced).
    State(Option<&'a str>),
}

/// The order folders take in the sidebar: Thunderbird's special folders first.
fn rank(role: Option<Role>) -> u8 {
    match role {
        Some(Role::Inbox) => 0,
        Some(Role::Drafts) => 1,
        Some(Role::Sent) => 2,
        Some(Role::Archive) => 3,
        Some(Role::All) => 4,
        Some(Role::Junk) => 5,
        Some(Role::Trash) => 6,
        None => 7,
    }
}

/// The folders in the sidebar's order: each one's position and depth, children right under their parent.
fn tree(folders: &[RemoteFolder]) -> Vec<(usize, u32)> {
    let ids: HashMap<&str, usize> = folders.iter().enumerate().map(|(n, f)| (f.id.as_str(), n)).collect();
    let mut children: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (n, f) in folders.iter().enumerate() {
        let parent = f.parent.as_deref().and_then(|p| ids.get(p).copied());
        children.entry(parent).or_default().push(n);
    }
    for list in children.values_mut() {
        list.sort_by_key(|&n| (rank(folders[n].role), folders[n].name.to_lowercase()));
    }
    let mut out = Vec::with_capacity(folders.len());
    let mut stack: Vec<(usize, u32)> = children
        .get(&None)
        .map_or_else(Vec::new, |top| top.iter().rev().map(|&n| (n, 0)).collect());
    while let Some((n, depth)) = stack.pop() {
        out.push((n, depth));
        if let Some(kids) = children.get(&Some(n)) {
            stack.extend(kids.iter().rev().map(|&k| (k, depth + 1)));
        }
    }
    out
}

const FOLDER: &str = "id, account_id, remote_id, parent_id, name, role, depth, unread, total, sync_state, older";

fn folder(r: &Row<'_>) -> rusqlite::Result<FolderRow> {
    let role: Option<String> = r.get(5)?;
    Ok(FolderRow {
        id: r.get(0)?,
        account_id: r.get(1)?,
        remote_id: r.get(2)?,
        parent_id: r.get(3)?,
        name: r.get(4)?,
        role: role.as_deref().and_then(Role::from_key),
        depth: r.get(6)?,
        unread: r.get(7)?,
        total: r.get(8)?,
        sync_state: r.get(9)?,
        older: r.get(10)?,
    })
}

pub(crate) const MESSAGE: &str = "m.id, m.folder_id, m.account_id, m.remote_id, m.message_id, m.from_name, m.from_address, m.to_addrs, \
     m.cc_addrs, m.reply_to, m.subject, m.preview, m.received, m.unread, m.flagged, m.has_attachment, \
     m.attachment_name, m.attachment_size, m.size";

pub(crate) fn message(r: &Row<'_>) -> rusqlite::Result<MessageRow> {
    Ok(MessageRow {
        id: r.get(0)?,
        folder_id: r.get(1)?,
        account_id: r.get(2)?,
        remote_id: r.get(3)?,
        message_id: r.get(4)?,
        from_name: r.get(5)?,
        from_address: r.get(6)?,
        to: r.get(7)?,
        cc: r.get(8)?,
        reply_to: r.get(9)?,
        subject: r.get(10)?,
        preview: r.get(11)?,
        received: r.get(12)?,
        unread: r.get(13)?,
        flagged: r.get(14)?,
        has_attachment: r.get(15)?,
        attachment_name: r.get(16)?,
        attachment_size: r.get(17)?,
        size: u64::try_from(r.get::<_, i64>(18)?).unwrap_or(0),
    })
}

/// Whether a message not kept before is new mail.
#[derive(Debug, Clone, Copy, Default)]
struct News {
    /// For the notifications: a sync of a primed folder brought it.
    fresh: bool,
    /// For the alerts, which check it ([`Store::alert_candidates`]).
    alerting: bool,
}

/// What the alerts look at in the batch being applied to a folder.
struct Watched {
    /// An alert is on for the folder's account, and the folder is one mail arrives in.
    on: bool,
    /// The folder is up to date but for this batch: all it brings is new.
    primed: bool,
    /// While it fills: from when on what it brings is new.
    since: Option<i64>,
    /// When the account was added: what is older was in it already, and is not new for being moved.
    added: i64,
}

/// How far the server's clock may be behind this one, in seconds.
pub const CLOCK_SLACK: i64 = 120;

impl Watched {
    fn takes(&self, h: &Header) -> bool {
        let after = |at: i64| h.received == 0 || h.received >= at - CLOCK_SLACK;
        self.on
            && if self.primed {
                after(self.added)
            } else {
                self.since.is_some_and(after)
            }
    }
}

/// Writes a message's headers into a folder, keeping what a body already filled in when the server sends them
/// empty; its id. A message not kept before is new mail as `news` says.
fn upsert(tx: &Transaction<'_>, folder_id: i64, account_id: i64, h: &Header, news: News) -> rusqlite::Result<i64> {
    let id: i64 = tx.query_row(
        "INSERT INTO messages (id, folder_id, account_id, remote_id, message_id, from_name, from_address, to_addrs,
             cc_addrs, reply_to, subject, preview, received, unread, flagged, has_attachment, size, fresh, alerting)
         VALUES ((SELECT MAX(l.id, COALESCE((SELECT MAX(id) FROM messages), 0)) + 1 FROM last_message l),
             ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
         ON CONFLICT (folder_id, remote_id) DO UPDATE SET
             message_id = excluded.message_id, from_name = excluded.from_name,
             from_address = excluded.from_address,
             to_addrs = CASE excluded.to_addrs WHEN '' THEN to_addrs ELSE excluded.to_addrs END,
             cc_addrs = CASE excluded.cc_addrs WHEN '' THEN cc_addrs ELSE excluded.cc_addrs END,
             reply_to = CASE excluded.reply_to WHEN '' THEN reply_to ELSE excluded.reply_to END,
             subject = excluded.subject,
             preview = CASE excluded.preview WHEN '' THEN preview ELSE excluded.preview END,
             received = excluded.received, unread = excluded.unread, flagged = excluded.flagged,
             has_attachment = excluded.has_attachment, size = excluded.size, stale = 0
         RETURNING id",
        params![
            folder_id,
            account_id,
            h.id,
            h.message_id,
            h.from_name,
            h.from_address,
            h.to,
            h.cc,
            h.reply_to,
            h.subject,
            h.preview,
            h.received,
            h.unread,
            h.flagged,
            h.has_attachment,
            i64::try_from(h.size).unwrap_or(i64::MAX),
            news.fresh,
            news.alerting
        ],
        |r| r.get(0),
    )?;
    let sender = format!("{} {}", h.from_name, h.from_address);
    let recipients = format!("{} {}", h.to, h.cc);
    let indexed = tx.execute(
        "UPDATE search SET subject = ?2, sender = ?3, recipients = ?4 WHERE rowid = ?1",
        params![id, h.subject, sender, recipients],
    )?;
    if indexed == 0 {
        tx.execute(
            "INSERT INTO search (rowid, subject, sender, recipients, body) VALUES (?1, ?2, ?3, ?4, '')",
            params![id, h.subject, sender, recipients],
        )?;
    }
    Ok(id)
}

/// The FTS5 query for what the person typed: every word, as a prefix.
fn match_query(text: &str) -> Option<String> {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| w.replace('"', ""))
        .filter(|w| !w.is_empty())
        .map(|w| format!("\"{w}\"*"))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

macro_rules! archive {
    () => {
        "(f.role = 'archive' OR (f.role = 'all' AND NOT EXISTS (SELECT 1 FROM messages i JOIN folders fi
         ON fi.id = i.folder_id WHERE fi.account_id = f.account_id AND fi.role = 'inbox'
         AND m.message_id != '' AND i.message_id = m.message_id)))"
    };
}
const ARCHIVE: &str = archive!();

impl Store {
    /// Writes an account's folders as the server lists them: new ones added, gone ones removed with their messages,
    /// the rest renamed, moved and recounted. Sync states are kept; the version moves only when something changed.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn replace_folders(&self, account_id: i64, folders: &[RemoteFolder]) -> Result<(), Error> {
        let order = tree(folders);
        let mut db = self.db();
        let tx = db.transaction()?;
        let existing: HashMap<String, i64> = {
            let mut q = tx.prepare("SELECT remote_id, id FROM folders WHERE account_id = ?1")?;
            q.query_map([account_id], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?
        };
        let in_step: Option<i64> = tx.query_row(
            "SELECT MAX(synced) FROM folders WHERE account_id = ?1",
            [account_id],
            |r| r.get(0),
        )?;
        let mut changes = 0;
        let mut ids = HashMap::new();
        for (position, &(n, depth)) in order.iter().enumerate() {
            let f = &folders[n];
            let position = i64::try_from(position).unwrap_or(i64::MAX);
            let role = f.role.map(Role::key);
            let id =
                if let Some(&id) = existing.get(&f.id) {
                    changes += tx.execute(
                        "UPDATE folders SET parent_remote = ?2, name = ?3, role = ?4, position = ?5, depth = ?6,
                         unread = ?7, total = ?8
                     WHERE id = ?1 AND (parent_remote IS NOT ?2 OR name IS NOT ?3 OR role IS NOT ?4
                         OR position IS NOT ?5 OR depth IS NOT ?6 OR unread IS NOT ?7 OR total IS NOT ?8)",
                        params![id, f.parent, f.name, role, position, depth, f.unread, f.total],
                    )?;
                    id
                } else {
                    changes += 1;
                    tx.query_row(
                    "INSERT INTO folders (account_id, remote_id, parent_remote, name, role, position, depth, unread,
                         total, news_since)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) RETURNING id",
                    params![account_id, f.id, f.parent, f.name, role, position, depth, f.unread, f.total, in_step],
                    |r| r.get(0),
                )?
                };
            ids.insert(f.id.as_str(), id);
        }
        for f in folders {
            let parent = f.parent.as_deref().and_then(|p| ids.get(p));
            changes += tx.execute(
                "UPDATE folders SET parent_id = ?2 WHERE id = ?1 AND parent_id IS NOT ?2",
                params![ids[f.id.as_str()], parent],
            )?;
        }
        let kept: Vec<i64> = ids.values().copied().collect();
        let marks = vec!["?"; kept.len()].join(",");
        let gone = if kept.is_empty() {
            "DELETE FROM folders WHERE account_id = ?1".to_owned()
        } else {
            format!("DELETE FROM folders WHERE account_id = ?1 AND id NOT IN ({marks})")
        };
        let mut values: Vec<i64> = vec![account_id];
        values.extend(kept);
        changes += tx.execute(&gone, params_from_iter(values))?;
        tx.commit()?;
        drop(db);
        if changes > 0 {
            self.changed();
        }
        Ok(())
    }

    /// An account's folders in the sidebar's order; every account's when `account_id` is none.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn folders(&self, account_id: Option<i64>) -> Result<Vec<FolderRow>, Error> {
        let db = self.db();
        let mut q = db.prepare(&format!(
            "SELECT {FOLDER} FROM folders WHERE ?1 IS NULL OR account_id = ?1 ORDER BY account_id, position"
        ))?;
        Ok(q.query_map([account_id], folder)?.collect::<Result<_, _>>()?)
    }

    /// One folder.
    ///
    /// # Errors
    /// [`Error::Missing`] when there is none with that id.
    pub fn folder(&self, id: i64) -> Result<FolderRow, Error> {
        self.db()
            .query_row(&format!("SELECT {FOLDER} FROM folders WHERE id = ?1"), [id], folder)
            .optional()?
            .ok_or_else(|| Error::Missing(format!("a pasta {id}")))
    }

    /// An account's folder with this role.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn folder_by_role(&self, account_id: i64, role: Role) -> Result<Option<FolderRow>, Error> {
        Ok(self
            .db()
            .query_row(
                &format!("SELECT {FOLDER} FROM folders WHERE account_id = ?1 AND role = ?2 ORDER BY position LIMIT 1"),
                params![account_id, role.key()],
                folder,
            )
            .optional()?)
    }

    /// Applies one batch of a folder's changes with the state it ends at. The last batch of a sync started over
    /// ([`Store::apply_restarted`]) also takes away the messages it did not list again.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn apply(&self, folder_id: i64, batch: &Batch) -> Result<(), Error> {
        self.apply_when(folder_id, batch, Over::Any, None).map(|_| ())
    }

    /// Applies the first batch of a sync started over from no state, in one transaction with what the restart does
    /// to the messages kept: with [`Restart::SameIds`] they stay, each until the fresh sync lists it again or
    /// completes without it; with [`Restart::NewIds`] they go.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn apply_restarted(&self, folder_id: i64, batch: &Batch, restart: Restart) -> Result<(), Error> {
        self.apply_when(folder_id, batch, Over::Any, Some(restart)).map(|_| ())
    }

    /// Applies a batch that was asked for from the folder's state `from`: its changes always (they are the server's
    /// messages as they are), its state only when the folder is still at `from`, so a sync that moved the folder on
    /// meanwhile is not rolled back. Whether the state was written.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn apply_from(&self, folder_id: i64, batch: &Batch, from: Option<&str>) -> Result<bool, Error> {
        self.apply_when(folder_id, batch, Over::State(from), None)
    }

    /// Applies a batch, its state over the one `over` allows, first doing `restart` to the messages kept.
    fn apply_when(
        &self,
        folder_id: i64,
        batch: &Batch,
        over: Over<'_>,
        restart: Option<Restart>,
    ) -> Result<bool, Error> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let (account_id, primed): (i64, bool) = tx.query_row(
            "SELECT account_id, primed FROM folders WHERE id = ?1",
            [folder_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        // Only a sync's own batches bring new mail, and only into a folder whose first sync is done: a fill, a sync
        // started over and older messages fetched below the kept ones are mail that was already there.
        let fresh = primed && restart.is_none() && matches!(over, Over::Any);
        if restart.is_some() {
            // What reached the server since the folder was last in step is new, though the whole folder comes again.
            tx.execute(
                "UPDATE folders SET news_since = CASE primed WHEN 1 THEN synced ELSE news_since END WHERE id = ?1",
                [folder_id],
            )?;
        }
        let watched = tx.query_row(
            "SELECT COALESCE(f.role, '') NOT IN ('sent', 'drafts') AND EXISTS (SELECT 1 FROM alerts a
                 WHERE a.active = 1 AND (a.account_id IS NULL OR a.account_id = f.account_id)),
                 f.news_since, c.created
             FROM folders f JOIN accounts c ON c.id = f.account_id WHERE f.id = ?1",
            [folder_id],
            |r| {
                Ok(Watched {
                    on: r.get::<_, bool>(0)? && matches!(over, Over::Any),
                    primed: fresh,
                    since: r.get(1)?,
                    added: r.get(2)?,
                })
            },
        )?;
        let mut gone = 0;
        match restart {
            Some(Restart::SameIds) => {
                tx.execute("UPDATE messages SET stale = 1 WHERE folder_id = ?1", [folder_id])?;
            }
            Some(Restart::NewIds) => {
                gone += tx.execute("DELETE FROM messages WHERE folder_id = ?1", [folder_id])?;
            }
            None => {}
        }
        if restart.is_some() {
            tx.execute("UPDATE folders SET older = 0, primed = 0 WHERE id = ?1", [folder_id])?;
        }
        for change in &batch.changes {
            match change {
                Change::Upsert(h) => {
                    let news = News {
                        fresh,
                        alerting: watched.takes(h),
                    };
                    upsert(&tx, folder_id, account_id, h, news)?;
                }
                Change::Flags { id, unread, flagged } => {
                    tx.execute(
                        "UPDATE messages SET unread = ?3, flagged = COALESCE(?4, flagged)
                         WHERE folder_id = ?1 AND remote_id = ?2",
                        params![folder_id, id, unread, flagged],
                    )?;
                }
                Change::Remove(id) => {
                    tx.execute(
                        "DELETE FROM messages WHERE folder_id = ?1 AND remote_id = ?2",
                        params![folder_id, id],
                    )?;
                }
            }
        }
        let written = match over {
            Over::Any => {
                // The fresh sync is complete: what it did not list again is no longer on the server.
                if !batch.more {
                    gone += tx.execute("DELETE FROM messages WHERE folder_id = ?1 AND stale = 1", [folder_id])?;
                }
                tx.execute(
                    "UPDATE folders SET sync_state = ?2, synced = ?3, primed = (primed OR NOT ?4) WHERE id = ?1",
                    params![folder_id, batch.state, now(), batch.more],
                )?
            }
            Over::State(from) => tx.execute(
                "UPDATE folders SET sync_state = ?2, synced = ?3 WHERE id = ?1 AND sync_state IS ?4",
                params![folder_id, batch.state, now(), from],
            )?,
        };
        tx.commit()?;
        drop(db);
        if !batch.changes.is_empty() || gone > 0 {
            self.changed();
        }
        Ok(written > 0)
    }

    /// Recounts whether older messages wait on the server below the ones kept: the server's `total` for the folder is
    /// more than it keeps. A fetch of older messages that brought none (`exhausted`) ends the wait whatever the counts
    /// say, so the list does not ask again.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn refresh_older(&self, folder_id: i64, total: u32, exhausted: bool) -> Result<(), Error> {
        self.db().execute(
            "UPDATE folders SET older = (NOT ?3 AND ?2 > (SELECT COUNT(*) FROM messages WHERE folder_id = ?1))
             WHERE id = ?1",
            params![folder_id, total, exhausted],
        )?;
        Ok(())
    }

    /// The newest messages of a list, and whether more are kept below them.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn list(&self, query: &Query, flagged_only: bool, limit: u32) -> Result<(Vec<MessageRow>, bool), Error> {
        let flagged = if flagged_only { " AND m.flagged = 1" } else { "" };
        let (filter, args): (&str, Vec<rusqlite::types::Value>) = match query {
            // Gmail has no archive folder: its archive is All Mail without what is still in the inbox.
            Query::Role(Role::Archive) => (ARCHIVE, vec![]),
            Query::AccountRole(account, Role::Archive) => {
                (concat!("f.account_id = ?1 AND ", archive!()), vec![(*account).into()])
            }
            Query::Role(role) => ("f.role = ?1", vec![role.key().to_owned().into()]),
            Query::AccountRole(account, role) => (
                "f.role = ?1 AND f.account_id = ?2",
                vec![role.key().to_owned().into(), (*account).into()],
            ),
            Query::Folder(id) => ("f.id = ?1", vec![(*id).into()]),
        };
        let sql = format!(
            "SELECT {MESSAGE} FROM messages m JOIN folders f ON f.id = m.folder_id
             WHERE {filter}{flagged} ORDER BY m.received DESC, m.id DESC LIMIT {}",
            u64::from(limit) + 1
        );
        let db = self.db();
        let mut q = db.prepare(&sql)?;
        let mut rows: Vec<MessageRow> = q
            .query_map(params_from_iter(args), message)?
            .collect::<Result<_, _>>()?;
        let more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
        rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        Ok((rows, more))
    }

    /// One message.
    ///
    /// # Errors
    /// [`Error::Missing`] when there is none with that id.
    pub fn message(&self, id: i64) -> Result<MessageRow, Error> {
        self.db()
            .query_row(
                &format!("SELECT {MESSAGE} FROM messages m WHERE m.id = ?1"),
                [id],
                message,
            )
            .optional()?
            .ok_or_else(|| Error::Missing(format!("a mensagem {id}")))
    }

    /// Messages that match every word typed, newest first: subject, sender, recipients and the bodies kept.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn search(&self, text: &str, limit: u32) -> Result<Vec<MessageRow>, Error> {
        let Some(query) = match_query(text) else {
            return Ok(Vec::new());
        };
        let db = self.db();
        let mut q = db.prepare(&format!(
            "SELECT {MESSAGE} FROM search s JOIN messages m ON m.id = s.rowid
             WHERE search MATCH ?1 ORDER BY m.received DESC LIMIT ?2"
        ))?;
        Ok(q.query_map(params![query, limit], message)?.collect::<Result<_, _>>()?)
    }

    /// Marks messages read or unread, flagged or not, as an act did on the server.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn set_flags(&self, ids: &[i64], unread: Option<bool>, flagged: Option<bool>) -> Result<(), Error> {
        let mut db = self.db();
        let tx = db.transaction()?;
        for id in ids {
            tx.execute(
                "UPDATE messages SET unread = COALESCE(?2, unread), flagged = COALESCE(?3, flagged) WHERE id = ?1",
                params![id, unread, flagged],
            )?;
        }
        tx.commit()?;
        drop(db);
        self.changed();
        Ok(())
    }

    /// Removes messages, as a move or a delete did on the server.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn remove_messages(&self, ids: &[i64]) -> Result<(), Error> {
        let mut db = self.db();
        let tx = db.transaction()?;
        for id in ids {
            tx.execute("DELETE FROM messages WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        drop(db);
        self.changed();
        Ok(())
    }

    /// Moves a message to another folder of its account under the id the server gave it there, with its body; the
    /// id it has here afterwards.
    ///
    /// # Errors
    /// When the message is gone or the database cannot be written.
    pub fn move_message(&self, id: i64, folder_id: i64, remote_id: &str) -> Result<i64, Error> {
        let row = self.message(id)?;
        let mut db = self.db();
        let tx = db.transaction()?;
        let header = Header {
            id: remote_id.to_owned(),
            message_id: row.message_id,
            from_name: row.from_name,
            from_address: row.from_address,
            to: row.to,
            cc: row.cc,
            reply_to: row.reply_to,
            subject: row.subject,
            preview: row.preview,
            received: row.received,
            unread: row.unread,
            flagged: row.flagged,
            has_attachment: row.has_attachment,
            size: row.size,
        };
        let moved = upsert(&tx, folder_id, row.account_id, &header, News::default())?;
        tx.execute(
            "UPDATE messages SET attachment_name = ?2, attachment_size = ?3,
                 alerting = (SELECT o.alerting FROM messages o WHERE o.id = ?4)
             WHERE id = ?1",
            params![moved, row.attachment_name, row.attachment_size, id],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO bodies (message_id, html, attachments, fetched)
             SELECT ?2, html, attachments, fetched FROM bodies WHERE message_id = ?1",
            params![id, moved],
        )?;
        tx.execute(
            "UPDATE search SET body = (SELECT body FROM search WHERE rowid = ?1) WHERE rowid = ?2",
            params![id, moved],
        )?;
        if moved != id {
            tx.execute("DELETE FROM messages WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        drop(db);
        self.changed();
        Ok(moved)
    }

    /// The page kept for a message.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn body(&self, id: i64) -> Result<Option<Opened>, Error> {
        let row: Option<(String, String, String, String, String, String)> = self
            .db()
            .query_row(
                "SELECT b.html, b.attachments, m.to_addrs, m.cc_addrs, m.reply_to, m.preview
                 FROM bodies b JOIN messages m ON m.id = b.message_id WHERE b.message_id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()?;
        row.map(|(html, attachments, to, cc, reply_to, preview)| {
            Ok(Opened {
                html,
                attachments: serde_json::from_str(&attachments).map_err(|e| Error::Data(e.to_string()))?,
                to,
                cc,
                reply_to,
                preview,
                text: String::new(),
            })
        })
        .transpose()
    }

    /// Keeps a message's page, and fills in the recipients, preview and attachment the list lacked.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn put_body(&self, id: i64, opened: &Opened) -> Result<(), Error> {
        let attachments = serde_json::to_string(&opened.attachments).map_err(|e| Error::Data(e.to_string()))?;
        let first = opened.attachments.first();
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO bodies (message_id, html, attachments, fetched) VALUES (?1, ?2, ?3, ?4)",
            params![id, opened.html, attachments, now()],
        )?;
        tx.execute(
            "UPDATE messages SET
                 to_addrs = CASE ?2 WHEN '' THEN to_addrs ELSE ?2 END,
                 cc_addrs = CASE ?3 WHEN '' THEN cc_addrs ELSE ?3 END,
                 reply_to = CASE ?4 WHEN '' THEN reply_to ELSE ?4 END,
                 preview = CASE preview WHEN '' THEN ?5 ELSE preview END,
                 has_attachment = CASE WHEN ?6 IS NULL THEN has_attachment ELSE 1 END,
                 attachment_name = COALESCE(?6, attachment_name),
                 attachment_size = COALESCE(?7, attachment_size)
             WHERE id = ?1",
            params![
                id,
                opened.to,
                opened.cc,
                opened.reply_to,
                opened.preview,
                first.map(|a| &a.name),
                first.map(|a| &a.size)
            ],
        )?;
        tx.execute(
            "UPDATE search SET body = ?2, recipients = ?3 WHERE rowid = ?1",
            params![id, opened.text, format!("{} {}", opened.to, opened.cc)],
        )?;
        tx.commit()?;
        drop(db);
        self.changed();
        Ok(())
    }

    /// How many messages of a folder are kept.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn count(&self, folder_id: i64) -> Result<u64, Error> {
        let n: i64 = self
            .db()
            .query_row("SELECT COUNT(*) FROM messages WHERE folder_id = ?1", [folder_id], |r| {
                r.get(0)
            })?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// The unread inbox messages that arrived since the last call, oldest first, now no longer new.
    ///
    /// # Errors
    /// When the database cannot be read or written.
    pub fn take_arrived(&self) -> Result<Vec<MessageRow>, Error> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let arrived = tx
            .prepare(&format!(
                "SELECT {MESSAGE} FROM messages m JOIN folders f ON f.id = m.folder_id
                 WHERE m.fresh = 1 AND m.unread = 1 AND f.role = 'inbox' ORDER BY m.id"
            ))?
            .query_map([], message)?
            .collect::<Result<Vec<_>, _>>()?;
        tx.execute("UPDATE messages SET fresh = 0 WHERE fresh = 1", [])?;
        tx.commit()?;
        Ok(arrived)
    }

    /// How many inbox messages are unread, across every account.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn inbox_unread(&self) -> Result<u64, Error> {
        let n: i64 = self.db().query_row(
            "SELECT COUNT(*) FROM messages m JOIN folders f ON f.id = m.folder_id
             WHERE m.unread = 1 AND f.role = 'inbox'",
            [],
            |r| r.get(0),
        )?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// The newest messages of a folder whose body is not kept yet, up to `limit`: Thunderbird's autosync order.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn missing_bodies(&self, folder_id: i64, limit: u32) -> Result<Vec<MessageRow>, Error> {
        let db = self.db();
        let mut q = db.prepare(&format!(
            "SELECT {MESSAGE} FROM messages m LEFT JOIN bodies b ON b.message_id = m.id
             WHERE m.folder_id = ?1 AND b.message_id IS NULL ORDER BY m.received DESC LIMIT ?2"
        ))?;
        Ok(q.query_map(params![folder_id, limit], message)?
            .collect::<Result<_, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_word_matches_as_a_prefix() {
        assert_eq!(match_query("rel ana").as_deref(), Some("\"rel\"* \"ana\"*"));
    }

    #[test]
    fn quotes_typed_do_not_break_the_query() {
        assert_eq!(match_query("a\"b").as_deref(), Some("\"ab\"*"));
    }

    #[test]
    fn special_folders_come_first() {
        let f = |id: &str, role| RemoteFolder {
            id: id.into(),
            parent: None,
            name: id.into(),
            role,
            unread: 0,
            total: 0,
        };
        let folders = [
            f("Zeta", None),
            f("Lixo", Some(Role::Trash)),
            f("Entrada", Some(Role::Inbox)),
        ];

        let order: Vec<&str> = tree(&folders).iter().map(|&(n, _)| folders[n].id.as_str()).collect();

        assert_eq!(order, ["Entrada", "Lixo", "Zeta"]);
    }
}
