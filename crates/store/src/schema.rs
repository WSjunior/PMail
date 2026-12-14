//! The database's tables, created on first open and upgraded by version (`PRAGMA user_version`).

use rusqlite::Connection;

use crate::Error;

/// Each entry upgrades the database from the version before it; the database's version is how many have run.
const STEPS: &[&str] = &[
    r"
CREATE TABLE prefs (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- An account and its identity, as Thunderbird's mail.account / mail.identity / mail.server prefs hold them.
CREATE TABLE accounts (
    id            INTEGER PRIMARY KEY,
    kind          TEXT    NOT NULL,             -- exchange, google, imap
    name          TEXT    NOT NULL,             -- the account's name (Nome da conta)
    position      INTEGER NOT NULL,
    server        TEXT    NOT NULL,             -- JSON: the protocol's settings
    full_name     TEXT    NOT NULL DEFAULT '',
    email         TEXT    NOT NULL,
    reply_to      TEXT    NOT NULL DEFAULT '',
    organization  TEXT    NOT NULL DEFAULT '',
    signature     TEXT    NOT NULL DEFAULT '',
    sign_replies  INTEGER NOT NULL DEFAULT 1,
    sign_forwards INTEGER NOT NULL DEFAULT 0,
    check_new     INTEGER NOT NULL DEFAULT 1,
    check_minutes INTEGER NOT NULL DEFAULT 10,
    delete_now    INTEGER NOT NULL DEFAULT 0,
    created       INTEGER NOT NULL
);

-- Passwords and refresh tokens, keyed as Thunderbird's logins.json keys them; the secret is AES-256-GCM.
CREATE TABLE logins (
    id       INTEGER PRIMARY KEY,
    origin   TEXT    NOT NULL,
    realm    TEXT    NOT NULL,
    username TEXT    NOT NULL,
    secret   BLOB    NOT NULL,
    updated  INTEGER NOT NULL,
    UNIQUE (origin, realm, username)
);

CREATE TABLE folders (
    id            INTEGER PRIMARY KEY,
    account_id    INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    remote_id     TEXT    NOT NULL,
    parent_remote TEXT,
    parent_id     INTEGER,
    name          TEXT    NOT NULL,
    role          TEXT,
    position      INTEGER NOT NULL,
    depth         INTEGER NOT NULL DEFAULT 0,
    unread        INTEGER NOT NULL DEFAULT 0,
    total         INTEGER NOT NULL DEFAULT 0,
    sync_state    TEXT,
    synced        INTEGER,
    older         INTEGER NOT NULL DEFAULT 0,   -- older messages wait on the server (IMAP's window)
    UNIQUE (account_id, remote_id)
);

CREATE TABLE messages (
    id              INTEGER PRIMARY KEY,
    folder_id       INTEGER NOT NULL REFERENCES folders (id) ON DELETE CASCADE,
    account_id      INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    remote_id       TEXT    NOT NULL,
    message_id      TEXT    NOT NULL DEFAULT '',
    from_name       TEXT    NOT NULL DEFAULT '',
    from_address    TEXT    NOT NULL DEFAULT '',
    to_addrs        TEXT    NOT NULL DEFAULT '',
    cc_addrs        TEXT    NOT NULL DEFAULT '',
    reply_to        TEXT    NOT NULL DEFAULT '',
    subject         TEXT    NOT NULL DEFAULT '',
    preview         TEXT    NOT NULL DEFAULT '',
    received        INTEGER NOT NULL DEFAULT 0,
    unread          INTEGER NOT NULL DEFAULT 0,
    flagged         INTEGER NOT NULL DEFAULT 0,
    has_attachment  INTEGER NOT NULL DEFAULT 0,
    attachment_name TEXT    NOT NULL DEFAULT '',
    attachment_size TEXT    NOT NULL DEFAULT '',
    size            INTEGER NOT NULL DEFAULT 0,
    UNIQUE (folder_id, remote_id)
);
CREATE INDEX messages_by_date ON messages (folder_id, received DESC);
CREATE INDEX messages_by_account ON messages (account_id, received DESC);

-- A message's page once opened or prefetched: Thunderbird's offline store.
CREATE TABLE bodies (
    message_id  INTEGER PRIMARY KEY REFERENCES messages (id) ON DELETE CASCADE,
    html        TEXT    NOT NULL,
    attachments TEXT    NOT NULL,               -- JSON: [{id, name, size}]
    fetched     INTEGER NOT NULL
);

-- Full-text search over the headers and the bodies already here, rowid = messages.id.
CREATE VIRTUAL TABLE search USING fts5 (
    subject, sender, recipients, body,
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER messages_gone AFTER DELETE ON messages BEGIN
    DELETE FROM search WHERE rowid = old.id;
END;

CREATE TABLE books (
    id         INTEGER PRIMARY KEY,
    account_id INTEGER REFERENCES accounts (id) ON DELETE CASCADE,
    kind       TEXT    NOT NULL,                -- personal, collected, carddav, exchange
    name       TEXT    NOT NULL,
    url        TEXT    NOT NULL DEFAULT '',
    sync_state TEXT,
    synced     INTEGER,
    error      TEXT    NOT NULL DEFAULT ''
);

CREATE TABLE contacts (
    id           INTEGER PRIMARY KEY,
    book_id      INTEGER NOT NULL REFERENCES books (id) ON DELETE CASCADE,
    uid          TEXT    NOT NULL,
    remote_id    TEXT    NOT NULL DEFAULT '',
    etag         TEXT    NOT NULL DEFAULT '',
    name         TEXT    NOT NULL DEFAULT '',
    first        TEXT    NOT NULL DEFAULT '',
    last         TEXT    NOT NULL DEFAULT '',
    nickname     TEXT    NOT NULL DEFAULT '',
    organization TEXT    NOT NULL DEFAULT '',
    title        TEXT    NOT NULL DEFAULT '',
    address      TEXT    NOT NULL DEFAULT '',
    birthday     TEXT    NOT NULL DEFAULT '',
    notes        TEXT    NOT NULL DEFAULT '',
    phones       TEXT    NOT NULL DEFAULT '[]', -- JSON array
    popularity   INTEGER NOT NULL DEFAULT 0,    -- Thunderbird's PopularityIndex: one per message sent to it
    dirty        INTEGER NOT NULL DEFAULT 0,    -- changed here, not yet on the server
    deleted      INTEGER NOT NULL DEFAULT 0,    -- deleted here, not yet on the server
    modified     INTEGER NOT NULL,
    UNIQUE (book_id, uid)
);

CREATE TABLE contact_emails (
    contact_id INTEGER NOT NULL REFERENCES contacts (id) ON DELETE CASCADE,
    position   INTEGER NOT NULL,
    email      TEXT    NOT NULL COLLATE NOCASE,
    PRIMARY KEY (contact_id, position)
);
CREATE INDEX contact_emails_by_email ON contact_emails (email);
",
    r"
-- Bumped by every write of a contact: a push clears `dirty` only when the contact is still the version it sent.
ALTER TABLE contacts ADD COLUMN revision INTEGER NOT NULL DEFAULT 0;
-- Kept from before the folder's sync started over and not listed again yet: gone once the fresh sync is complete.
ALTER TABLE messages ADD COLUMN stale INTEGER NOT NULL DEFAULT 0;
",
    r"
-- The folder's first complete sync is done: what a later sync adds has just reached the server.
ALTER TABLE folders ADD COLUMN primed INTEGER NOT NULL DEFAULT 0;
UPDATE folders SET primed = 1 WHERE sync_state IS NOT NULL;
-- Added by a sync of a primed folder: new mail, until the desktop has taken it to announce.
ALTER TABLE messages ADD COLUMN fresh INTEGER NOT NULL DEFAULT 0;
CREATE INDEX messages_unread ON messages (folder_id) WHERE unread = 1;
CREATE INDEX messages_fresh ON messages (folder_id) WHERE fresh = 1;
",
    r"
-- What agents did through the `pmail` commands: the settings' activity.
CREATE TABLE activity (
    id    INTEGER PRIMARY KEY,
    at    INTEGER NOT NULL,
    kind  TEXT    NOT NULL,
    count INTEGER NOT NULL,
    line  TEXT    NOT NULL
);
CREATE INDEX activity_by_time ON activity (at);
",
];

/// Brings the database to the latest version.
pub fn migrate(db: &Connection) -> Result<(), Error> {
    let version: usize = db
        .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
        .map(|v| usize::try_from(v).unwrap_or(0))?;
    for (n, step) in STEPS.iter().enumerate().skip(version) {
        db.execute_batch(&format!("BEGIN; {step} PRAGMA user_version = {}; COMMIT;", n + 1))?;
    }
    Ok(())
}
