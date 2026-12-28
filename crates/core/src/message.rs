use serde::{Deserialize, Serialize};

/// One email as the inbox shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Message {
    pub id: String,
    pub from: Sender,
    /// The account it arrived in, as the person named it ("Pessoal", "Trabalho").
    pub account: String,
    pub subject: String,
    /// What the list shows under the subject.
    pub preview: String,
    pub body: String,
    /// When it arrived, already formatted for the list ("09:42") and for the open message.
    pub time: String,
    pub date: String,
    /// When it arrived, in Unix seconds, so lists from several accounts merge in order; 0 when unknown.
    pub received: i64,
    pub section: Section,
    pub category: Category,
    /// The id of the collapsed [`Group`](crate::Group) it belongs to, if any.
    pub group: Option<String>,
    pub unread: bool,
    pub vip: bool,
    pub flagged: bool,
    /// A short summary shown above the body.
    pub summary: Option<String>,
    /// Quick replies offered under the summary.
    pub replies: Vec<String>,
    pub attachment: Option<Attachment>,
    /// Where an answer goes when it is not the sender, comma-separated: the `Reply-To`, or the recipients of a
    /// message the account sent. Empty for the sender.
    pub reply_to: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sender {
    pub name: String,
    pub address: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    /// What the mailbox fetches the file by.
    pub id: String,
    pub name: String,
    /// Already formatted ("284 KB").
    pub size: String,
}

/// Where a message sits in the list, top to bottom.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Section {
    Priority,
    Today,
    Yesterday,
    /// Before yesterday.
    #[default]
    Earlier,
}

impl Section {
    /// The key the view filters on.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Priority => "priority",
            Self::Today => "today",
            Self::Yesterday => "yesterday",
            Self::Earlier => "earlier",
        }
    }
}

/// The inbox tab a message belongs to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Category {
    #[default]
    Primary,
    Shopping,
    Transactions,
    Updates,
}

impl Category {
    /// The key the view filters on.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Shopping => "shopping",
            Self::Transactions => "transactions",
            Self::Updates => "updates",
        }
    }
}
