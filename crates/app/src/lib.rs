//! PMail's desktop window, drawn with GPUI through gpui-kit.
//!
//! The binary (`pmail`) is two processes (see `docs/architecture.md`): the [`service`], which holds the profile (the
//! accounts, their mail and the sync engine), and the window ([`shell`]), which opens [`MailWindow`] over a
//! [`link`] to it. The library holds both so the tests drive what the app runs.

#![expect(
    clippy::unreadable_literal,
    reason = "colours are written as 0xRRGGBB, the way design tools show them"
)]

pub mod accounts;
pub mod administration;
pub mod agents;
pub mod alerts;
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
pub mod link;
pub mod look;
mod net;
pub mod newmail;
pub mod organization;
pub mod prefs;
pub mod remote;
pub mod sample;
pub mod service;
pub mod settings;
pub mod shell;
pub mod source;
pub mod stored;
pub mod text;
pub mod update;
mod window;
pub mod wire;

pub use window::{MailWindow, Setup, bind_keys};
