//! The document laid out: one parley layout per paragraph, stacked, so each paragraph keeps its own alignment and
//! indent. Every question about where text is (a point's offset, a caret's box, a selection's boxes, the line
//! above) is answered here, in content coordinates: x from the canvas's left edge, y from the document's top.

use std::borrow::Cow;
use std::ops::Range;

use parley::{
    Affinity, Alignment, AlignmentOptions, BoundingBox, Cursor, FontContext, FontFamily, FontStyle, FontWeight,
    InlineBox, InlineBoxKind, Layout, LayoutContext, LineHeight, Selection, StyleProperty,
};
use pmail_editor::{Align, Block, Document, Rgb};

/// The ink of default text.
pub(crate) const INK: Rgb = Rgb(15, 23, 42);
/// The ink of a link without a color of its own.
pub(crate) const LINK: Rgb = Rgb(37, 99, 235);
/// The ink of list numbers and bullets.
pub(crate) const MARKER: Rgb = Rgb(71, 85, 105);
/// The text's size when the document sets none, in points.
pub(crate) const SIZE: f32 = 14.0;
/// The space around the text inside the canvas, in points.
pub(crate) const PAD: f32 = 18.0;
/// How far a list item or a quotation sits in from the left edge, in points.
pub(crate) const INDENT: f32 = 26.0;
/// The family text is drawn in when the document names none, and the fallback of the ones it names.
const FAMILY: &str = "Rubik";

/// A coordinate parley gives as `f64` (a box's edge), in points as the canvas takes them.
#[expect(
    clippy::cast_possible_truncation,
    reason = "canvas coordinates are far inside f32's range"
)]
pub(crate) fn points(value: f64) -> f32 {
    value as f32
}

/// The brush parley carries per glyph run: the run's color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ink(pub(crate) Rgb);

impl Default for Ink {
    fn default() -> Self {
        Self(INK)
    }
}

/// The tallest a picture is drawn, in points.
const PICTURE_HEIGHT: f32 = 320.0;

/// A picture's drawn size: its pixels as points, shrunk to fit `available` wide and [`PICTURE_HEIGHT`] tall.
#[expect(
    clippy::cast_precision_loss,
    reason = "a picture's side is far below f32's exact range"
)]
fn fit(width: u32, height: u32, available: f32) -> (f32, f32) {
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    let scale = (available / w).min(PICTURE_HEIGHT / h).min(1.0);
    (w * scale, h * scale)
}

/// A paragraph laid out.
pub(crate) struct Laid {
    /// Its text's byte range in the document.
    pub(crate) range: Range<usize>,
    /// Its text, laid out from (0, 0).
    pub(crate) layout: Layout<Ink>,
    /// Where its layout's origin sits in content coordinates.
    pub(crate) left: f32,
    pub(crate) top: f32,
    /// What it is, for the marks drawn beside it.
    pub(crate) block: Block,
    /// Its number, laid out, when it is an item of a numbered list.
    pub(crate) number: Option<Layout<Ink>>,
}

impl Laid {
    fn bottom(&self) -> f32 {
        self.top + self.layout.height()
    }

    /// A caret at document offset `at`, which lies in this paragraph.
    fn cursor(&self, at: usize) -> Cursor {
        Cursor::from_byte_index(&self.layout, at - self.range.start, Affinity::Downstream)
    }

    fn moved(&self, area: BoundingBox) -> BoundingBox {
        let (x, y) = (f64::from(self.left), f64::from(self.top));
        BoundingBox::new(area.x0 + x, area.y0 + y, area.x1 + x, area.y1 + y)
    }
}

/// The whole document laid out, and the contexts parley lays it out with.
pub(crate) struct Text {
    fonts: FontContext,
    layouts: LayoutContext<Ink>,
    pub(crate) paragraphs: Vec<Laid>,
}

impl Text {
    /// Contexts that know the app's own font besides the system's.
    pub(crate) fn new(font: &'static [u8]) -> Self {
        let mut fonts = FontContext::new();
        fonts
            .collection
            .register_fonts(parley::fontique::Blob::new(std::sync::Arc::new(font)), None);
        Self {
            fonts,
            layouts: LayoutContext::new(),
            paragraphs: Vec::new(),
        }
    }

    /// Lays `document` out in lines at most `width` points wide, edge to edge of the canvas.
    pub(crate) fn lay_out(&mut self, document: &Document, width: f32) {
        self.paragraphs.clear();
        let mut top = PAD;
        let mut count = 0;
        for (range, paragraph) in document.paragraphs() {
            count = if paragraph.block == Block::Ordered {
                count + 1
            } else {
                0
            };
            let left = PAD
                + if paragraph.block == Block::Paragraph {
                    0.0
                } else {
                    INDENT
                };
            // A picture's object character is laid out as a zero-width space of the same three bytes, so offsets
            // stay the document's, with the picture as an inline box at its place.
            let text = document.text()[range.clone()].replace('\u{fffc}', "\u{200b}");
            let available = (width - left - PAD).max(1.0);
            let mut builder = self.layouts.ranged_builder(&mut self.fonts, &text, 1.0, true);
            builder.push_default(StyleProperty::FontFamily(FontFamily::Source(FAMILY.into())));
            builder.push_default(StyleProperty::FontSize(SIZE));
            builder.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(1.5)));
            builder.push_default(StyleProperty::Brush(Ink::default()));
            for (part, style) in document.runs_in(range.clone()) {
                let local = part.start - range.start..part.end - range.start;
                if style.bold {
                    builder.push(StyleProperty::FontWeight(FontWeight::BOLD), local.clone());
                }
                if style.italic {
                    builder.push(StyleProperty::FontStyle(FontStyle::Italic), local.clone());
                }
                if style.underline || style.link.is_some() {
                    builder.push(StyleProperty::Underline(true), local.clone());
                }
                if style.strike {
                    builder.push(StyleProperty::Strikethrough(true), local.clone());
                }
                let color = style.color.or(style.link.as_ref().map(|_| LINK));
                if let Some(color) = color {
                    builder.push(StyleProperty::Brush(Ink(color)), local.clone());
                }
                if let Some(size) = style.size {
                    builder.push(StyleProperty::FontSize(f32::from(size)), local.clone());
                }
                if let Some(image) = &style.image {
                    let (w, h) = fit(image.width, image.height, available);
                    for (at, _) in text[local.clone()].char_indices() {
                        builder.push_inline_box(InlineBox {
                            id: (part.start + at) as u64,
                            kind: InlineBoxKind::InFlow,
                            index: local.start + at,
                            width: w,
                            height: h,
                        });
                    }
                }
                if let Some(family) = &style.family {
                    let list = format!("\"{}\", {FAMILY}", family.replace('"', ""));
                    builder.push(StyleProperty::FontFamily(FontFamily::Source(Cow::Owned(list))), local);
                }
            }
            let mut layout = builder.build(&text);
            layout.break_all_lines(Some(available));
            let alignment = match paragraph.align {
                Align::Start => Alignment::Start,
                Align::Center => Alignment::Center,
                Align::End => Alignment::End,
                Align::Justify => Alignment::Justify,
            };
            layout.align(alignment, AlignmentOptions::default());
            let number = (paragraph.block == Block::Ordered).then(|| {
                let label = format!("{count}.");
                let mut builder = self.layouts.ranged_builder(&mut self.fonts, &label, 1.0, true);
                builder.push_default(StyleProperty::FontFamily(FontFamily::Source(FAMILY.into())));
                builder.push_default(StyleProperty::FontSize(SIZE));
                builder.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(1.5)));
                builder.push_default(StyleProperty::Brush(Ink(MARKER)));
                let mut layout = builder.build(&label);
                layout.break_all_lines(None);
                layout
            });
            let laid = Laid {
                range,
                layout,
                left,
                top,
                block: paragraph.block,
                number,
            };
            top = laid.bottom();
            self.paragraphs.push(laid);
        }
    }

    /// The document's height, its padding included.
    pub(crate) fn height(&self) -> f32 {
        self.paragraphs.last().map_or(0.0, Laid::bottom) + PAD
    }

    /// The paragraph that holds document offset `at` (a line break's offset belongs to the paragraph it ends).
    fn holding(&self, at: usize) -> Option<&Laid> {
        self.paragraphs
            .iter()
            .find(|laid| laid.range.contains(&at) || laid.range.end == at)
    }

    /// The paragraph a point at height `y` falls in: the nearest one when it is above the first or below the last.
    fn at_height(&self, y: f32) -> Option<&Laid> {
        self.paragraphs
            .iter()
            .find(|laid| y < laid.bottom())
            .or(self.paragraphs.last())
    }

    /// The document offset nearest the point (`x`, `y`).
    pub(crate) fn offset_at(&self, x: f32, y: f32) -> usize {
        self.at_height(y).map_or(0, |laid| {
            laid.range.start + Cursor::from_point(&laid.layout, x - laid.left, y - laid.top).index()
        })
    }

    /// The box of a caret at document offset `at`.
    pub(crate) fn caret(&self, at: usize) -> Option<BoundingBox> {
        let laid = self.holding(at)?;
        Some(laid.moved(laid.cursor(at).geometry(&laid.layout, 1.5)))
    }

    /// The boxes that cover the text between offsets `a` and `b`, in either order.
    pub(crate) fn selection(&self, a: usize, b: usize) -> Vec<BoundingBox> {
        let (start, end) = (a.min(b), a.max(b));
        let mut boxes = Vec::new();
        for laid in &self.paragraphs {
            if laid.range.end < start || laid.range.start > end {
                continue;
            }
            let (from, to) = (start.max(laid.range.start), end.min(laid.range.end));
            let selection = Selection::new(laid.cursor(from), laid.cursor(to));
            boxes.extend(
                selection
                    .geometry(&laid.layout)
                    .into_iter()
                    .map(|(area, _)| laid.moved(area)),
            );
            // A selection that runs past the paragraph's end covers its line break too, as a sliver.
            if end > laid.range.end
                && let Some(caret) = self.caret(laid.range.end)
            {
                boxes.push(BoundingBox::new(caret.x0, caret.y0, caret.x0 + 5.0, caret.y1));
            }
        }
        boxes
    }

    /// The offset a caret at `at` reaches moving `lines` lines down (up when negative), keeping to `x`.
    pub(crate) fn line_move(&self, at: usize, lines: isize, x: f32) -> usize {
        let Some(caret) = self.caret(at) else { return at };
        // The middle of the caret's line, moved by whole lines of the caret's height.
        let height = points(caret.y1 - caret.y0);
        #[expect(clippy::cast_precision_loss, reason = "a line count is small")]
        let y = points(caret.y0 + caret.y1) / 2.0 + height * lines as f32;
        if y < PAD {
            return 0;
        }
        if y > self.height() - PAD {
            return self.paragraphs.last().map_or(at, |laid| laid.range.end);
        }
        self.offset_at(x, y)
    }

    /// The offsets of the start and end of the visual line that holds `at`.
    pub(crate) fn line_bounds(&self, at: usize) -> Option<Range<usize>> {
        let laid = self.holding(at)?;
        let selection = Selection::new(laid.cursor(at), laid.cursor(at));
        let start = selection.line_start(&laid.layout, false).focus().index();
        let end = selection.line_end(&laid.layout, false).focus().index();
        Some(laid.range.start + start..laid.range.start + end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static RUBIK: &[u8] = include_bytes!("../../assets/fonts/Rubik.ttf");

    fn laid(text: &str, width: f32) -> Text {
        let mut document = Document::default();
        document.insert(0, text);
        let mut laid = Text::new(RUBIK);
        laid.lay_out(&document, width);
        laid
    }

    #[test]
    fn a_point_on_the_second_paragraph_lands_in_its_text() {
        let text = laid("um\ndois", 400.0);
        let second = &text.paragraphs[1];
        let at = text.offset_at(PAD + 1.0, second.top + 2.0);
        assert_eq!(at, 3);
    }

    #[test]
    fn a_point_past_a_line_end_lands_at_that_end() {
        let text = laid("um\ndois", 400.0);
        let first = &text.paragraphs[0];
        assert_eq!(text.offset_at(390.0, first.top + 2.0), 2);
    }

    #[test]
    fn a_point_below_the_text_lands_at_its_end() {
        let text = laid("um\ndois", 400.0);
        assert_eq!(text.offset_at(390.0, 1000.0), 7);
    }

    #[test]
    fn moving_down_a_line_keeps_to_the_column() {
        let text = laid("abc\nabc", 400.0);
        let x = text.caret(2).map_or(0.0, |caret| points(caret.x0));
        assert_eq!(text.line_move(2, 1, x), 6);
    }

    #[test]
    fn moving_up_from_the_first_line_goes_to_the_start() {
        let text = laid("abc\nabc", 400.0);
        assert_eq!(text.line_move(2, -1, 30.0), 0);
    }

    #[test]
    fn a_long_paragraph_wraps_into_lines_of_its_own() {
        let text = laid("palavra palavra palavra palavra palavra", 120.0);
        assert!(text.paragraphs[0].layout.lines().count() > 1);
    }

    #[test]
    fn the_end_of_a_wrapped_line_is_before_the_next_lines_start() {
        let text = laid("palavra palavra palavra palavra palavra", 120.0);
        let first = text.line_bounds(0).unwrap_or_default();
        assert!(first.start == 0 && first.end > 0 && first.end < 39);
    }
}
