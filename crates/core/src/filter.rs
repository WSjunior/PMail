//! The filters an account's server runs on the mail that arrives (Exchange's inbox rules, Gmail's filters), so they
//! work with PMail closed.

use serde::{Deserialize, Serialize};

/// Words looked for in a message's headers: any word of a field is enough, and every field that has words must match.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Terms {
    /// In the sender: an address, or a piece of one such as its domain.
    pub from: Vec<String>,
    /// In the recipients.
    pub to: Vec<String>,
    pub subject: Vec<String>,
}

impl Terms {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.from.is_empty() && self.to.is_empty() && self.subject.is_empty()
    }
}

/// A filter the server has.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filter {
    pub id: String,
    /// Empty on a server that names none (Gmail).
    pub name: String,
    pub enabled: bool,
    pub when: Terms,
    /// What keeps a message out of the filter: here one field that matches is enough.
    pub unless: Terms,
    /// The folder it files in; empty for none.
    pub folder: String,
    /// Whether the message stays in the inbox too.
    pub keep: bool,
    /// Conditions and actions PMail does not write, in the server's words.
    pub also: Vec<String>,
}

/// A filter to create.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewFilter {
    pub name: String,
    pub when: Terms,
    pub unless: Terms,
    pub folder: String,
    /// Leave the message in the inbox and show it in the folder too.
    pub keep: bool,
    /// Let Exchange drop the rules Outlook keeps to itself, which it asks for before changing any.
    pub drop_outlook: bool,
}
