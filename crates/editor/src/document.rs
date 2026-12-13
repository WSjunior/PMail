//! The document and its edits.

use std::ops::Range;

use crate::style::{Align, Block, Change, Image, Style};
use crate::{html, paste};

/// The character an image stands on in the text.
const OBJECT: &str = "\u{fffc}";

/// Rich text being composed: its text, the styles over it as runs that cover the text end to end, and one
/// [`Paragraph`] per line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    text: String,
    runs: Vec<Run>,
    paragraphs: Vec<Paragraph>,
}

/// A paragraph's own style.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Paragraph {
    /// What it is: plain, a list item or a quotation.
    pub block: Block,
    /// How its lines line up.
    pub align: Align,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            text: String::new(),
            runs: Vec::new(),
            paragraphs: vec![Paragraph::default()],
        }
    }
}

/// A stretch of `len` bytes in one style. Runs are never empty and two neighbours never share a style.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Run {
    len: usize,
    style: Style,
}

impl Document {
    /// The plain text, paragraphs separated by `\n`.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Inserts `text` at byte offset `at`, in the style a caret there types with ([`Self::caret_style`]).
    pub fn insert(&mut self, at: usize, text: &str) {
        let style = self.caret_style(at);
        self.insert_styled(at, text, style);
    }

    /// Inserts `text` at byte offset `at` in `style`.
    pub fn insert_styled(&mut self, at: usize, text: &str, style: Style) {
        if text.is_empty() {
            return;
        }
        let paragraph = self.paragraph_at(at);
        let copy = self.paragraphs[paragraph];
        let breaks = text.matches('\n').count();
        let after = paragraph + 1;
        self.paragraphs.splice(after..after, std::iter::repeat_n(copy, breaks));
        self.text.insert_str(at, text);
        let index = self.split(at);
        self.runs.insert(index, Run { len: text.len(), style });
        self.normalize();
    }

    /// Inserts `image` at byte offset `at`, as one object character (U+FFFC) in the caret's style.
    pub fn insert_image(&mut self, at: usize, image: Image) {
        let mut style = self.caret_style(at);
        style.image = Some(image);
        self.insert_styled(at, OBJECT, style);
    }

    /// Removes the bytes in `range`.
    pub fn delete(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        let joined = self.paragraph_at(range.start) + 1..=self.paragraph_at(range.end);
        self.paragraphs.drain(joined);
        self.text.replace_range(range.clone(), "");
        let runs = self.splice(range);
        self.runs.drain(runs);
        self.normalize();
    }

    /// Applies `change` to the text in `range`.
    pub fn apply(&mut self, range: Range<usize>, change: &Change) {
        if range.is_empty() {
            return;
        }
        let runs = self.splice(range);
        match *change {
            Change::Toggle(mark) => {
                let on = !self.runs[runs.clone()].iter().all(|run| run.style.has(mark));
                for run in &mut self.runs[runs] {
                    run.style.set(mark, on);
                }
            }
            ref valued => {
                for run in &mut self.runs[runs] {
                    run.style.set_value(valued);
                }
            }
        }
        self.normalize();
    }

    /// The style text typed at `at` takes: the character's before it in the same paragraph, else the first one's
    /// after it there, else the line break's that ends the paragraph before.
    #[must_use]
    pub fn caret_style(&self, at: usize) -> Style {
        let before = self.text[..at].chars().next_back().map(|c| (at - c.len_utf8(), c));
        let after = self.text[at..].chars().next();
        let offset = match (before, after) {
            (Some((offset, c)), _) if c != '\n' => offset,
            (_, Some(c)) if c != '\n' => at,
            (Some((offset, _)), _) => offset,
            (None, _) => return Style::default(),
        };
        self.runs()
            .find(|(range, _)| range.contains(&offset))
            .map_or_else(Style::default, |(_, style)| Style {
                image: None,
                ..style.clone()
            })
    }

    /// The runs with their byte ranges, in order.
    pub fn runs(&self) -> impl Iterator<Item = (Range<usize>, &Style)> {
        self.runs.iter().scan(0, |start, run| {
            let range = *start..*start + run.len;
            *start = range.end;
            Some((range, &run.style))
        })
    }

    /// The runs' parts inside `within`, with their byte ranges, in order.
    pub fn runs_in(&self, within: Range<usize>) -> impl Iterator<Item = (Range<usize>, &Style)> {
        self.runs()
            .skip_while(move |(range, _)| range.end <= within.start)
            .take_while(move |(range, _)| range.start < within.end)
            .map(move |(range, style)| (range.start.max(within.start)..range.end.min(within.end), style))
    }

    /// Makes every paragraph `range` touches a `block`, or plain paragraphs when all of them already are.
    pub fn toggle_block(&mut self, range: Range<usize>, block: Block) {
        let touched = self.paragraph_at(range.start)..=self.paragraph_at(range.end);
        let block = if self.paragraphs[touched.clone()].iter().all(|p| p.block == block) {
            Block::Paragraph
        } else {
            block
        };
        for paragraph in &mut self.paragraphs[touched] {
            paragraph.block = block;
        }
    }

    /// Aligns every paragraph `range` touches.
    pub fn set_align(&mut self, range: Range<usize>, align: Align) {
        let touched = self.paragraph_at(range.start)..=self.paragraph_at(range.end);
        for paragraph in &mut self.paragraphs[touched] {
            paragraph.align = align;
        }
    }

    /// The paragraphs with the byte range of their text (the line break that ends one is in neither).
    pub fn paragraphs(&self) -> impl Iterator<Item = (Range<usize>, &Paragraph)> {
        let mut start = 0;
        self.text
            .split('\n')
            .zip(&self.paragraphs)
            .map(move |(line, paragraph)| {
                let range = start..start + line.len();
                start = range.end + 1;
                (range, paragraph)
            })
    }

    /// The index of the paragraph that holds byte `offset`.
    fn paragraph_at(&self, offset: usize) -> usize {
        self.text[..offset].matches('\n').count()
    }

    /// The document HTML from another app shows, read as a browser reads it. `image` gives each picture's size
    /// from its `src`, or none to leave the picture out.
    pub fn from_html(html: &str, mut image: impl FnMut(&str) -> Option<(u32, u32)>) -> Self {
        paste::read(html, &mut image)
    }

    /// Inserts `fragment` at byte offset `at`, in its own styles. Its first line joins the paragraph `at` is in and
    /// its last takes that paragraph's rest; an empty paragraph takes the first line's style when it has one.
    pub fn paste(&mut self, at: usize, fragment: &Self) {
        if fragment.text.is_empty() {
            return;
        }
        let paragraph = self.paragraph_at(at);
        let line_start = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
        let line_empty = at == line_start && self.text[at..].chars().next().is_none_or(|c| c == '\n');
        if line_empty && fragment.paragraphs[0] != Paragraph::default() {
            self.paragraphs[paragraph] = fragment.paragraphs[0];
        }
        let after = paragraph + 1;
        self.paragraphs
            .splice(after..after, fragment.paragraphs[1..].iter().copied());
        self.text.insert_str(at, &fragment.text);
        let index = self.split(at);
        self.runs.splice(index..index, fragment.runs.iter().cloned());
        self.normalize();
    }

    /// Sets the style of the last paragraph.
    pub(crate) fn set_last_paragraph(&mut self, paragraph: Paragraph) {
        if let Some(last) = self.paragraphs.last_mut() {
            *last = paragraph;
        }
    }

    /// The document as the HTML body of a message.
    #[must_use]
    pub fn to_html(&self) -> String {
        html::write(self)
    }

    /// Splits the run across byte `offset`, so a run starts there, and returns that run's index (the run count at
    /// the text's end).
    fn split(&mut self, offset: usize) -> usize {
        let mut start = 0;
        for index in 0..self.runs.len() {
            let len = self.runs[index].len;
            if offset == start {
                return index;
            }
            if offset < start + len {
                let style = self.runs[index].style.clone();
                self.runs[index].len = offset - start;
                self.runs.insert(
                    index + 1,
                    Run {
                        len: start + len - offset,
                        style,
                    },
                );
                return index + 1;
            }
            start += len;
        }
        self.runs.len()
    }

    /// The indices of the runs that cover exactly `range`, splitting the runs at its ends.
    fn splice(&mut self, range: Range<usize>) -> Range<usize> {
        let first = self.split(range.start);
        let end = self.split(range.end);
        first..end
    }

    /// Drops empty runs and merges neighbours in the same style.
    fn normalize(&mut self) {
        self.runs.retain(|run| run.len > 0);
        self.runs.dedup_by(|next, kept| {
            let same = next.style == kept.style;
            if same {
                kept.len += next.len;
            }
            same
        });
    }
}
