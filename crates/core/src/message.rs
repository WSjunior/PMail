/// One email as the inbox shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sender {
    pub name: String,
    pub address: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    /// What the mailbox fetches the file by.
    pub id: String,
    pub name: String,
    /// Already formatted ("284 KB").
    pub size: String,
}

/// Where a message sits in the list, top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Priority,
    Today,
    Yesterday,
    /// Before yesterday.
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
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
