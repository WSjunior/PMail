//! PMail's mail model: messages, who sent them and how the inbox sorts them.
//!
//! It knows nothing of where mail comes from: a source (the sample, Exchange, a Google account) builds these types,
//! and the app draws them. [`html`] and [`mail`] hold what every source writes the same way: the page a message's
//! HTML is shown in, and the list's dates, sizes and addresses.

mod alert;
mod contact;
mod filter;
mod folder;
mod group;
pub mod html;
pub mod mail;
mod message;
mod origin;
pub mod phone;
pub mod sync;
pub mod vcard;

pub use alert::{Conditions, Notice, Seen, Subject, Target, clean};
pub use contact::{Contact, ContactBatch, ContactChange, RemoteContact};
pub use filter::{Filter, NewFilter, Terms};
pub use folder::FolderUse;
pub use group::{Group, Placement};
pub use message::{Attachment, Category, Message, Section, Sender};
pub use origin::{Authentication, Checker, Origin, UNALIGNED};
pub use phone::{ContactPhones, Phone, Repeat};

/// A fresh `OAuth2` access token on each call, or why none could be had: what IMAP, SMTP and `CardDAV` sign in with.
pub type TokenSource = std::sync::Arc<dyn Fn() -> Result<String, String> + Send + Sync>;
