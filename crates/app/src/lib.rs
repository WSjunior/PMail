//! PMail's desktop window, drawn with GPUI through gpui-kit.
//!
//! The binary (`pmail`) only loads the fonts and opens [`MailWindow`]; the library holds the window so the UI tests
//! drive the same view the app shows.

#![expect(
    clippy::unreadable_literal,
    reason = "colours are written as 0xRRGGBB, the way design tools show them"
)]

pub mod body;
pub mod look;
pub mod sample;
mod window;

pub use window::MailWindow;
