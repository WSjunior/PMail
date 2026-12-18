//! PMail's desktop window, drawn with GPUI through gpui-kit.
//!
//! The binary (`pmail`) loads the fonts, opens the profile (the accounts, their mail and the sync engine, see
//! `docs/architecture.md`) and opens [`MailWindow`]; the library holds the window so the UI tests drive the same view
//! the app shows.

#![expect(
    clippy::unreadable_literal,
    reason = "colours are written as 0xRRGGBB, the way design tools show them"
)]

pub mod accounts;
pub mod administration;
pub mod agents;
pub mod assistant;
pub mod body;
pub mod calendar;
pub mod cli;
pub mod compose;
pub mod contacts;
pub mod desktop;
pub mod engine;
pub mod exchange;
pub mod icons;
pub mod imap;
pub mod inbox;
pub mod instance;
pub mod look;
mod net;
pub mod newmail;
pub mod organization;
pub mod prefs;
pub mod remote;
pub mod sample;
pub mod settings;
pub mod source;
pub mod stored;
pub mod text;
pub mod update;
mod window;

pub use window::{MailWindow, Setup, bind_keys};
