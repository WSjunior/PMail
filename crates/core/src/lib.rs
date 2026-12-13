//! PMail's mail model: messages, who sent them and how the inbox sorts them.
//!
//! It knows nothing of where mail comes from: a source (the sample, Exchange, a Google account) builds these types,
//! and the app draws them. [`html`] and [`mail`] hold what every source writes the same way: the page a message's
//! HTML is shown in, and the list's dates, sizes and addresses.

mod group;
pub mod html;
pub mod mail;
mod message;

pub use group::{Group, Placement};
pub use message::{Attachment, Category, Message, Section, Sender};
