//! Inline styles and the changes that set them.

use std::fmt;

/// The inline style of a stretch of text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each mark is independent of the others, as in HTML"
)]
pub struct Style {
    /// `<b>`.
    pub bold: bool,
    /// `<i>`.
    pub italic: bool,
    /// `<u>`.
    pub underline: bool,
    /// `<s>`.
    pub strike: bool,
    /// The text's color.
    pub color: Option<Rgb>,
    /// The color behind the text (a highlight).
    pub background: Option<Rgb>,
    /// The font size, in CSS pixels.
    pub size: Option<u16>,
    /// The font family's name.
    pub family: Option<String>,
    /// The address the text links to.
    pub link: Option<String>,
    /// The picture an object character (U+FFFC) stands for; none on text.
    pub image: Option<Image>,
}

/// A picture in the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// Where its bytes are: a `data:` URL while composing.
    pub source: String,
    /// Its size in pixels.
    pub width: u32,
    pub height: u32,
}

/// An opaque color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl fmt::Display for Rgb {
    /// `#rrggbb`, as CSS writes it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

impl Style {
    /// Whether `mark` is on.
    #[must_use]
    pub fn has(&self, mark: Mark) -> bool {
        *self.flag(mark)
    }

    fn flag(&self, mark: Mark) -> &bool {
        match mark {
            Mark::Bold => &self.bold,
            Mark::Italic => &self.italic,
            Mark::Underline => &self.underline,
            Mark::Strike => &self.strike,
        }
    }

    fn flag_mut(&mut self, mark: Mark) -> &mut bool {
        match mark {
            Mark::Bold => &mut self.bold,
            Mark::Italic => &mut self.italic,
            Mark::Underline => &mut self.underline,
            Mark::Strike => &mut self.strike,
        }
    }

    /// Turns `mark` on or off.
    pub fn set(&mut self, mark: Mark, on: bool) {
        *self.flag_mut(mark) = on;
    }

    /// Applies `change` to this style alone: a toggle flips its mark, a valued change sets its value.
    pub fn apply(&mut self, change: &Change) {
        match *change {
            Change::Toggle(mark) => self.set(mark, !self.has(mark)),
            ref valued => self.set_value(valued),
        }
    }

    /// Sets the value a valued `change` names; a toggle, which depends on the rest of its range, changes nothing.
    pub(crate) fn set_value(&mut self, change: &Change) {
        match change {
            Change::Toggle(_) => {}
            Change::Color(color) => self.color = *color,
            Change::Background(color) => self.background = *color,
            Change::Size(size) => self.size = *size,
            Change::Family(family) => self.family.clone_from(family),
            Change::Link(link) => self.link.clone_from(link),
        }
    }
}

/// An inline mark, on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// `<b>`.
    Bold,
    /// `<i>`.
    Italic,
    /// `<u>`.
    Underline,
    /// `<s>`.
    Strike,
}

/// A change of style the editor applies to a range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Turns the mark on over the whole range, or off when all of it already has it.
    Toggle(Mark),
    /// Sets the text's color, or clears it.
    Color(Option<Rgb>),
    /// Sets the highlight, or clears it.
    Background(Option<Rgb>),
    /// Sets the font size in CSS pixels, or clears it.
    Size(Option<u16>),
    /// Sets the font family, or clears it.
    Family(Option<String>),
    /// Sets the link's address, or clears it.
    Link(Option<String>),
}

/// What a paragraph is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Block {
    /// A plain paragraph.
    #[default]
    Paragraph,
    /// An item of a bulleted list.
    Bullet,
    /// An item of a numbered list.
    Ordered,
    /// A paragraph of a quotation.
    Quote,
}

/// How a paragraph's lines line up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Align {
    /// Against the start edge.
    #[default]
    Start,
    /// Centered.
    Center,
    /// Against the end edge.
    End,
    /// Stretched to both edges.
    Justify,
}
