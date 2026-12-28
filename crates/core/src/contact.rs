//! A contact as the address book keeps it, with the fields Thunderbird's contact card edits, and what a server's
//! address book hands the local store when it syncs (`CardDAV` for Google, the Contacts folder for Exchange).

use serde::{Deserialize, Serialize};

/// One person in an address book.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Contact {
    /// The vCard `UID`: stable across syncs.
    pub uid: String,
    /// The name to show (vCard `FN`).
    pub name: String,
    pub first: String,
    pub last: String,
    pub nickname: String,
    /// The first is the primary address.
    pub emails: Vec<String>,
    pub phones: Vec<String>,
    pub organization: String,
    pub title: String,
    /// The postal address as one line.
    pub address: String,
    /// `YYYY-MM-DD`, or empty.
    pub birthday: String,
    pub notes: String,
}

impl Contact {
    /// The name to show: the one written (trimmed), else Thunderbird's default display name, the first and last
    /// names joined by a space; empty when there is neither.
    #[must_use]
    pub fn shown_name(&self) -> String {
        let name = self.name.trim();
        if name.is_empty() {
            Self::joined_name(&self.first, &self.last)
        } else {
            name.to_owned()
        }
    }

    /// Thunderbird's default display name: the first and last names, trimmed, joined by one space.
    #[must_use]
    pub fn joined_name(first: &str, last: &str) -> String {
        [first.trim(), last.trim()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// A contact as a server knows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteContact {
    /// What the server calls it by: a `CardDAV` href, an EWS `ItemId`.
    pub id: String,
    /// The version the server gave it (a `CardDAV` etag, an EWS change key).
    pub etag: String,
    pub contact: Contact,
}

/// One change to a server's address book.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "upserts are the common change; boxing each costs more"
)]
pub enum ContactChange {
    Upsert(RemoteContact),
    /// Gone from the server, by its id.
    Remove(String),
}

/// What one address book sync brings: the changes, the state to resume from, and whether more wait.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContactBatch {
    pub changes: Vec<ContactChange>,
    pub state: String,
    pub more: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shown_name_is_the_written_one_trimmed() {
        let contact = Contact {
            name: " Ana Souza ".into(),
            first: "Ana".into(),
            ..Contact::default()
        };

        assert_eq!(contact.shown_name(), "Ana Souza");
    }

    #[test]
    fn without_a_name_the_first_and_last_are_shown() {
        let contact = Contact {
            name: " ".into(),
            first: " Ana ".into(),
            last: "Souza".into(),
            ..Contact::default()
        };

        assert_eq!(
            (
                contact.shown_name(),
                Contact::joined_name("", " Souza"),
                Contact::joined_name(" ", "")
            ),
            ("Ana Souza".to_owned(), "Souza".to_owned(), String::new())
        );
    }
}
