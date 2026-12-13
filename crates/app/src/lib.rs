//! PMail's desktop window, drawn with GPUI through gpui-kit.
//!
//! The binary (`pmail`) loads the fonts, picks the mailbox (the Exchange account, else the sample) and opens
//! [`MailWindow`]; the library holds the window so the UI tests drive the same view the app shows.

#![expect(
    clippy::unreadable_literal,
    reason = "colours are written as 0xRRGGBB, the way design tools show them"
)]

pub mod accounts;
pub mod body;
pub mod calendar;
pub mod combined;
pub mod compose;
pub mod exchange;
pub mod google;
pub mod icons;
pub mod inbox;
pub mod look;
pub mod prefs;
pub mod sample;
pub mod settings;
pub mod source;
mod window;

pub use window::{MailWindow, Setup, bind_keys};
