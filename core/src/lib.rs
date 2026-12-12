//! PMail's mail model: messages, who sent them and how the inbox sorts them.
//!
//! It knows nothing of Exact or of where mail comes from: a source (the sample today, IMAP later) builds these
//! types, and the data crate maps them onto the view's shapes.

mod group;
mod message;

pub use group::{Group, Placement};
pub use message::{Attachment, Category, Message, Section, Sender};
