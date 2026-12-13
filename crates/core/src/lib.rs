//! PMail's mail model: messages, who sent them and how the inbox sorts them.
//!
//! It knows nothing of where mail comes from: a source (the sample today, EWS or IMAP later) builds these
//! types, and the app draws them.

mod group;
mod message;

pub use group::{Group, Placement};
pub use message::{Attachment, Category, Message, Section, Sender};
