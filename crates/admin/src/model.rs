//! What the administration reads and changes, as the app shows it.

use std::fmt;

use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};

/// Who may join or leave a distribution group by themselves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Restriction {
    Open,
    #[default]
    Closed,
    /// The group's owners approve.
    ApprovalRequired,
}

impl Restriction {
    /// Exchange's name for it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Closed => "Closed",
            Self::ApprovalRequired => "ApprovalRequired",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Self {
        match text.trim() {
            "Open" => Self::Open,
            "ApprovalRequired" => Self::ApprovalRequired,
            _ => Self::Closed,
        }
    }
}

/// A distribution group, or a mail-enabled security group.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Group {
    /// Exchange's id for it: every change names the group by it.
    pub id: String,
    pub name: String,
    pub display_name: String,
    pub alias: String,
    pub address: String,
    /// Every address, Exchange's way (`SMTP:` the primary, `smtp:` the others).
    pub addresses: Vec<String>,
    /// Whether it is a security group too.
    pub security: bool,
    /// Its owners, by canonical name.
    pub owners: Vec<String>,
    pub join: Restriction,
    pub depart: Restriction,
    /// Whether only senders inside the organization may write to it.
    pub internal_only: bool,
    pub hidden: bool,
    /// The organizational unit it is in, by canonical name.
    pub unit: String,
}

/// A group's member.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub display_name: String,
    pub address: String,
    /// Exchange's kind of recipient (`UserMailbox`, `MailContact`, `MailUniversalDistributionGroup`…).
    pub kind: String,
}

/// A new group.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewGroup {
    pub name: String,
    pub display_name: String,
    pub alias: String,
    /// The primary address; empty lets Exchange's policy make it.
    pub address: String,
    pub security: bool,
    /// The organizational unit, by canonical name or distinguished name; empty is Exchange's default.
    pub unit: String,
    pub owners: Vec<String>,
    pub members: Vec<String>,
    pub join: Restriction,
    pub depart: Restriction,
    pub internal_only: bool,
    pub hidden: bool,
}

/// What an edit of a group changes: every field, as the form shows them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GroupChange {
    pub display_name: String,
    pub alias: String,
    pub address: String,
    pub owners: Vec<String>,
    pub join: Restriction,
    pub depart: Restriction,
    pub internal_only: bool,
    pub hidden: bool,
}

/// The kinds of mailbox.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MailboxKind {
    #[default]
    User,
    Shared,
    Room,
    Equipment,
    Other(String),
}

impl MailboxKind {
    #[must_use]
    pub fn parse(text: &str) -> Self {
        match text.trim() {
            "UserMailbox" => Self::User,
            "SharedMailbox" => Self::Shared,
            "RoomMailbox" => Self::Room,
            "EquipmentMailbox" => Self::Equipment,
            other => Self::Other(other.to_owned()),
        }
    }

    /// Its name in Portuguese, as Exchange's admin center shows it.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::User => "Usuário".to_owned(),
            Self::Shared => "Compartilhada".to_owned(),
            Self::Room => "Sala".to_owned(),
            Self::Equipment => "Equipamento".to_owned(),
            Self::Other(other) => other.clone(),
        }
    }
}

/// A mailbox.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mailbox {
    pub id: String,
    pub name: String,
    pub display_name: String,
    pub alias: String,
    pub address: String,
    pub addresses: Vec<String>,
    pub kind: MailboxKind,
    pub hidden: bool,
    /// Who its mail is forwarded to inside the organization, by canonical name.
    pub forward_to: String,
    /// An outside address its mail is forwarded to (`smtp:` dropped).
    pub forward_smtp: String,
    /// Whether forwarded mail is kept in the mailbox too.
    pub keep_forwarded: bool,
    /// Who may send on its behalf, by canonical name.
    pub send_on_behalf: Vec<String>,
    pub database: String,
    pub unit: String,
    pub user_principal: String,
    pub account: String,
    pub created: Option<NaiveDateTime>,
    /// The quotas, as Exchange writes them; `Unlimited` when none.
    pub warning_quota: String,
    pub send_quota: String,
    pub receive_quota: String,
    /// Whether the database's quotas apply instead of the mailbox's.
    pub database_quotas: bool,
}

/// What a mailbox holds and when it was last opened.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub bytes: Option<u64>,
    pub items: Option<u64>,
    pub last_logon: Option<NaiveDateTime>,
}

/// Who besides its owner may use a mailbox.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Access {
    /// Full access: opens it as their own.
    pub full: Vec<String>,
    /// Send as: writes as the mailbox.
    pub send_as: Vec<String>,
    /// Send on behalf: writes for it, with their own name shown.
    pub on_behalf: Vec<String>,
}

/// The rights [`Access`] lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Right {
    Full,
    SendAs,
    OnBehalf,
}

/// A new mailbox: a person's, with their account in the directory, or a shared, room or equipment one. Its
/// `Debug` leaves the password out.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewMailbox {
    pub kind: MailboxKind,
    pub first: String,
    pub last: String,
    pub display_name: String,
    /// The name in the directory; the display name when empty.
    pub name: String,
    pub alias: String,
    /// The account's logon name (`sAMAccountName`); a person's mailbox only.
    pub account: String,
    /// The user principal name; `<account>@<domain>` when empty.
    pub user_principal: String,
    /// The primary address; empty lets Exchange's policy make it.
    pub address: String,
    pub unit: String,
    /// A person's first password; generated when empty.
    pub password: String,
    pub must_change: bool,
    pub database: String,
}

impl fmt::Debug for NewMailbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewMailbox")
            .field("kind", &self.kind)
            .field("display_name", &self.display_name)
            .field("name", &self.name)
            .field("alias", &self.alias)
            .field("account", &self.account)
            .field("user_principal", &self.user_principal)
            .field("address", &self.address)
            .field("unit", &self.unit)
            .field("must_change", &self.must_change)
            .field("database", &self.database)
            .finish_non_exhaustive()
    }
}

/// What an edit of a mailbox changes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MailboxChange {
    pub display_name: String,
    pub alias: String,
    /// The primary address, then the others, plain.
    pub address: String,
    pub other_addresses: Vec<String>,
    pub hidden: bool,
    pub forward_to: String,
    pub forward_smtp: String,
    pub keep_forwarded: bool,
    /// Turns a person's mailbox into a shared one or back; none leaves it.
    pub kind: Option<MailboxKind>,
    pub database_quotas: bool,
    pub warning_quota: String,
    pub send_quota: String,
    pub receive_quota: String,
}

/// A mail contact: someone outside the organization in its address list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MailContact {
    pub id: String,
    pub name: String,
    pub display_name: String,
    pub alias: String,
    /// Where their mail goes (`SMTP:` dropped).
    pub external: String,
    pub hidden: bool,
    pub unit: String,
}

/// A new or changed mail contact.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContactFields {
    pub first: String,
    pub last: String,
    pub display_name: String,
    pub name: String,
    pub alias: String,
    pub external: String,
    pub unit: String,
    pub hidden: bool,
}

/// A recipient anyone may be picked from: a member, an owner, a delegate.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recipient {
    pub id: String,
    pub name: String,
    pub display_name: String,
    pub address: String,
    pub kind: String,
}

/// A user account in the directory.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is one of the account's states the directory keeps"
)]
pub struct User {
    pub dn: String,
    pub name: String,
    pub display_name: String,
    pub first: String,
    pub last: String,
    pub account: String,
    pub user_principal: String,
    pub mail: String,
    pub title: String,
    pub department: String,
    pub company: String,
    pub office: String,
    pub phone: String,
    pub mobile: String,
    pub description: String,
    pub enabled: bool,
    pub locked: bool,
    /// Whether its password never expires.
    pub never_expires: bool,
    /// Whether it must change its password at the next logon.
    pub must_change: bool,
    pub last_logon: Option<NaiveDateTime>,
    pub password_set: Option<NaiveDateTime>,
    pub created: Option<NaiveDateTime>,
    /// The groups it belongs to directly, by distinguished name.
    pub groups: Vec<String>,
}

/// What an edit of a user changes: the directory's descriptive fields.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserChange {
    pub display_name: String,
    pub first: String,
    pub last: String,
    pub title: String,
    pub department: String,
    pub company: String,
    pub office: String,
    pub phone: String,
    pub mobile: String,
    pub description: String,
}

/// A password reset. Its `Debug` leaves the password out.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reset {
    /// The new password; generated when empty.
    pub password: String,
    pub must_change: bool,
    pub unlock: bool,
}

impl fmt::Debug for Reset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reset")
            .field("must_change", &self.must_change)
            .field("unlock", &self.unlock)
            .finish_non_exhaustive()
    }
}

/// A group in the directory, for a user's memberships.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DirectoryGroup {
    pub dn: String,
    pub name: String,
    pub description: String,
    pub mail: String,
}

/// An organizational unit (or a container objects may go in).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Unit {
    pub dn: String,
    /// Its canonical name: `corp.example.com/Sales/Users`.
    pub path: String,
}

/// A domain the organization takes mail for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Domain {
    pub name: String,
    pub default: bool,
}

/// What [`crate::Admin::reach`] found: whether the directory and Exchange answer, and why not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reach {
    pub directory: Result<(), String>,
    pub exchange: Result<(), String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_should_leave_the_password_out() {
        let reset = Reset {
            password: "Segredo#2026".into(),
            must_change: true,
            unlock: false,
        };
        let new = NewMailbox {
            password: "Segredo#2026".into(),
            alias: "ana".into(),
            ..NewMailbox::default()
        };
        assert!(!format!("{reset:?}").contains("Segredo"));
        assert!(!format!("{new:?}").contains("Segredo"));
        assert!(format!("{new:?}").contains("ana"));
    }
}
