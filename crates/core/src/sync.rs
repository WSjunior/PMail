//! What a server hands the local store when it syncs: its folders, and the changes to one folder's messages since
//! the last sync, as Thunderbird's EWS `SyncFolderItems` and IMAP's UID ranges give them.
//!
//! Each protocol crate (`pmail-ews`, `pmail-imap`) builds these; the app's store applies them in order. A sync
//! state is opaque to the store: it keeps the string a batch ends with and hands it back on the next sync.

use serde::{Deserialize, Serialize};

/// A folder's job in the account, as IMAP's SPECIAL-USE attributes and EWS's distinguished folders name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Role {
    Inbox,
    Sent,
    Drafts,
    Trash,
    Archive,
    Junk,
    /// Gmail's All Mail, which holds every message whatever its labels.
    All,
}

impl Role {
    /// The name the store writes.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Inbox => "inbox",
            Self::Sent => "sent",
            Self::Drafts => "drafts",
            Self::Trash => "trash",
            Self::Archive => "archive",
            Self::Junk => "junk",
            Self::All => "all",
        }
    }

    /// The role [`key`](Self::key) names.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        [
            Self::Inbox,
            Self::Sent,
            Self::Drafts,
            Self::Trash,
            Self::Archive,
            Self::Junk,
            Self::All,
        ]
        .into_iter()
        .find(|role| role.key() == key)
    }
}

/// One folder as the server lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFolder {
    /// What the protocol calls it by: an EWS `FolderId`, an IMAP mailbox name as the server spells it.
    pub id: String,
    /// The folder it sits in; none for a top folder.
    pub parent: Option<String>,
    /// The name to show, decoded.
    pub name: String,
    pub role: Option<Role>,
    pub unread: u32,
    pub total: u32,
}

/// One message's headers and state, what the list shows without the body.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Header {
    /// The id the protocol's mailbox takes back for this message's body, attachments and acts.
    pub id: String,
    /// The `Message-ID`, without angle brackets; empty when the message has none.
    pub message_id: String,
    pub from_name: String,
    pub from_address: String,
    /// Comma-separated addresses; empty when the protocol does not give them with the headers.
    pub to: String,
    pub cc: String,
    pub reply_to: String,
    pub subject: String,
    /// The start of the text, for the list.
    pub preview: String,
    /// When it arrived, in Unix seconds.
    pub received: i64,
    pub unread: bool,
    pub flagged: bool,
    pub has_attachment: bool,
    /// In bytes; 0 when unknown.
    pub size: u64,
}

/// One change to a folder's messages.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "upserts are the common change; boxing each costs more"
)]
pub enum Change {
    /// A new message, or one whose headers changed.
    Upsert(Header),
    /// Only its read and flag state changed; `flagged` is none when the protocol did not say.
    Flags {
        id: String,
        unread: bool,
        flagged: Option<bool>,
    },
    /// Gone from the folder.
    Remove(String),
}

/// What one sync call brings: the changes, the state to resume from, and whether more changes wait.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Batch {
    pub changes: Vec<Change>,
    pub state: String,
    /// More changes wait on the server: call again with `state`.
    pub more: bool,
}
