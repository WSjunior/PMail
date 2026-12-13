//! The compose editor's document: text with inline styles, paragraphs with their own, the edits the editor makes
//! and the HTML a message carries.
//!
//! It knows nothing of Exact or of drawing: the GPU surface (`pmail-gpu`) lays the document out, turns pointer and
//! key input into these edits and publishes the HTML.

mod document;
mod html;
mod paste;
mod style;

pub use document::{Document, Paragraph};
pub use style::{Align, Block, Change, Image, Mark, Rgb, Style};
