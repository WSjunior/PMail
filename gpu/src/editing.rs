//! The editor's state and what each command does to it: the document, the selection, the style the next typed
//! text takes, the text an input method is composing, the undo history and the scroll.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use parley::Selection;
use pmail_editor::{Align, Block, Change, Document, Image, Mark, Paragraph, Style};
use vello::peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};

use std::fmt::Write as _;

use crate::layout::{PAD, Text, points};
use crate::protocol::{Command, Key, json_string};
use crate::{clipboard, picture};

/// How far apart two presses may be, in milliseconds, to count as a double click.
const DOUBLE_CLICK_MS: f64 = 400.0;
/// The most edits undo remembers.
const HISTORY: usize = 200;

/// A document and selection to go back to.
#[derive(Clone)]
struct Snapshot {
    document: Document,
    anchor: usize,
    focus: usize,
}

pub(crate) struct Editor {
    document: Document,
    /// Where the selection started and where it ends (the caret), as document offsets.
    anchor: usize,
    focus: usize,
    /// The style the next typed text takes, set by a style change with nothing selected.
    pending: Option<Style>,
    /// Text an input method is composing at the caret, drawn but not yet in the document.
    preedit: String,
    /// The column a run of up and down moves keeps to.
    column: Option<f32>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// The document as drawn (with the preedit in it), laid out.
    pub(crate) text: Text,
    width: f32,
    height: f32,
    /// How far the content is scrolled up, in points.
    pub(crate) scroll: f32,
    last_press: Option<(f64, usize)>,
    /// The decoded pictures in the document (or its undo history), by their `data:` URL.
    pub(crate) pictures: HashMap<String, ImageData>,
}

/// The character a picture stands on in the document.
const OBJECT: &str = "\u{fffc}";

impl Editor {
    pub(crate) fn new(font: &'static [u8]) -> Self {
        let mut editor = Self {
            document: Document::default(),
            anchor: 0,
            focus: 0,
            pending: None,
            preedit: String::new(),
            column: None,
            undo: Vec::new(),
            redo: Vec::new(),
            text: Text::new(font),
            width: 400.0,
            height: 200.0,
            scroll: 0.0,
            last_press: None,
            pictures: HashMap::new(),
        };
        editor.lay_out();
        editor
    }

    /// Starts over with `text`, plain, the caret at its start and no history.
    pub(crate) fn load(&mut self, text: &str) {
        self.document = Document::default();
        self.document.insert(0, text);
        (self.anchor, self.focus) = (0, 0);
        self.pending = None;
        self.preedit.clear();
        self.column = None;
        self.undo.clear();
        self.redo.clear();
        self.scroll = 0.0;
        self.lay_out();
    }

    /// The canvas's size in points. True when it changed.
    pub(crate) fn resize(&mut self, width: f32, height: f32) -> bool {
        if (width - self.width).abs() < 0.5 && (height - self.height).abs() < 0.5 {
            return false;
        }
        (self.width, self.height) = (width, height);
        self.lay_out();
        true
    }

    #[cfg(test)]
    pub(crate) fn document(&self) -> &Document {
        &self.document
    }

    /// The selection in the document as drawn: shifted past the preedit, which sits at the caret.
    pub(crate) fn drawn_selection(&self) -> (usize, usize) {
        let shift = |at: usize| if at >= self.focus { at + self.preedit.len() } else { at };
        (shift(self.anchor), shift(self.focus))
    }

    /// The document as drawn: the preedit at the caret, underlined.
    pub(crate) fn drawn(&self) -> Cow<'_, Document> {
        if self.preedit.is_empty() {
            return Cow::Borrowed(&self.document);
        }
        let mut drawn = self.document.clone();
        let mut style = self.typing_style();
        style.underline = true;
        drawn.insert_styled(self.focus, &self.preedit, style);
        Cow::Owned(drawn)
    }

    fn lay_out(&mut self) {
        let drawn = self.drawn().into_owned();
        self.text.lay_out(&drawn, self.width);
        self.reveal();
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.focus)..self.anchor.max(self.focus)
    }

    /// Moves the caret to `at`, extending the selection from its anchor when `extend`.
    fn move_to(&mut self, at: usize, extend: bool) {
        self.focus = at;
        if !extend {
            self.anchor = at;
        }
        self.pending = None;
    }

    /// Scrolls so the caret shows.
    fn reveal(&mut self) {
        let (_, caret) = self.drawn_selection();
        if let Some(area) = self.text.caret(caret) {
            let (top, bottom) = (points(area.y0), points(area.y1));
            if top < self.scroll + PAD / 2.0 {
                self.scroll = top - PAD / 2.0;
            } else if bottom > self.scroll + self.height - PAD / 2.0 {
                self.scroll = bottom - self.height + PAD / 2.0;
            }
        }
        self.clamp_scroll();
    }

    fn clamp_scroll(&mut self) {
        self.scroll = self.scroll.clamp(0.0, (self.text.height() - self.height).max(0.0));
    }

    /// Scrolls by a wheel's `dy`.
    pub(crate) fn wheel(&mut self, dy: f32) {
        self.scroll += dy;
        self.clamp_scroll();
    }

    /// A press at canvas point (`x`, `y`) at time `at_ms`: places the caret, extends the selection with `extend`,
    /// and selects the word on a second press at the same place.
    pub(crate) fn press(&mut self, x: f32, y: f32, extend: bool, at_ms: f64) {
        self.commit_preedit();
        let y = y + self.scroll;
        let at = self.text.offset_at(x, y);
        let double = self
            .last_press
            .is_some_and(|(then, there)| there == at && at_ms - then < DOUBLE_CLICK_MS);
        self.last_press = Some((at_ms, at));
        if double {
            if let Some(word) = self.word_at(x, y) {
                (self.anchor, self.focus) = (word.start, word.end);
                self.pending = None;
            }
        } else {
            self.move_to(at, extend);
        }
        self.column = None;
    }

    /// A drag to canvas point (`x`, `y`): extends the selection there.
    pub(crate) fn drag(&mut self, x: f32, y: f32) {
        let at = self.text.offset_at(x, y + self.scroll);
        self.move_to(at, true);
        self.reveal();
    }

    fn word_at(&self, x: f32, y: f32) -> Option<Range<usize>> {
        let laid = self
            .text
            .paragraphs
            .iter()
            .find(|laid| y < laid.top + laid.layout.height())?;
        let word = Selection::word_from_point(&laid.layout, x - laid.left, y - laid.top).text_range();
        Some(laid.range.start + word.start..laid.range.start + word.end)
    }

    /// Carries out `command`.
    pub(crate) fn command(&mut self, command: Command) {
        match command {
            Command::Insert(text) => {
                self.preedit.clear();
                self.type_text(&text);
            }
            Command::Preedit(text) => self.preedit = text,
            Command::Key(key) => self.key(&key),
            Command::Style(change) => self.style(&change),
            Command::Block(block) => {
                self.remember();
                let range = self.selection();
                self.document.toggle_block(range, block);
            }
            Command::Align(align) => {
                self.remember();
                let range = self.selection();
                self.document.set_align(range, align);
            }
            Command::Image(url) => self.insert_picture(url),
            Command::Paste(text) => {
                self.preedit.clear();
                self.paste(&text, clipboard::html().as_deref());
            }
            Command::Cut => self.delete_selection(),
            Command::SelectAll => (self.anchor, self.focus) = (0, self.document.text().len()),
        }
        self.lay_out();
    }

    /// Typed text in a preedit that a press interrupted stays typed, as it does in a text field.
    fn commit_preedit(&mut self) {
        if !self.preedit.is_empty() {
            let text = std::mem::take(&mut self.preedit);
            self.type_text(&text);
            self.lay_out();
        }
    }

    /// The style typed text takes: the pending one, else the selection's first character's, else the caret's.
    fn typing_style(&self) -> Style {
        if let Some(style) = &self.pending {
            return style.clone();
        }
        let range = self.selection();
        let first = self.document.text()[range.clone()]
            .chars()
            .next()
            .filter(|&c| c != '\n');
        let at = first.map_or(range.start, |c| range.start + c.len_utf8());
        self.document.caret_style(at)
    }

    fn type_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.remember();
        let style = self.typing_style();
        let range = self.selection();
        self.document.delete(range.clone());
        self.document.insert_styled(range.start, text, style);
        self.move_to(range.start + text.len(), false);
        self.column = None;
    }

    /// Pastes `html`'s formatted text in place of the selection, or `text` as typed when there is no HTML or it
    /// shows nothing.
    fn paste(&mut self, text: &str, html: Option<&str>) {
        let pictures = &mut self.pictures;
        let fragment = html
            .map(|html| Document::from_html(html, |url| decoded(pictures, url)))
            .filter(|fragment| !fragment.text().is_empty());
        let Some(fragment) = fragment else {
            return self.type_text(text);
        };
        self.remember();
        let range = self.selection();
        self.document.delete(range.clone());
        self.document.paste(range.start, &fragment);
        self.move_to(range.start + fragment.text().len(), false);
        self.column = None;
    }

    /// Puts the picture `url` holds in at the caret, in place of the selection; nothing when it is no picture.
    fn insert_picture(&mut self, url: String) {
        let Some((width, height)) = decoded(&mut self.pictures, &url) else {
            return;
        };
        self.remember();
        let range = self.selection();
        self.document.delete(range.clone());
        let image = Image {
            source: url,
            width,
            height,
        };
        self.document.insert_image(range.start, image);
        self.move_to(range.start + OBJECT.len(), false);
    }

    fn delete_selection(&mut self) {
        let range = self.selection();
        if range.is_empty() {
            return;
        }
        self.remember();
        self.document.delete(range.clone());
        self.move_to(range.start, false);
    }

    /// Deletes from the caret to `to` (either side of it).
    fn delete_to(&mut self, to: usize) {
        (self.anchor, self.focus) = (self.focus, to);
        self.delete_selection();
    }

    fn style(&mut self, change: &Change) {
        let range = self.selection();
        if range.is_empty() {
            let mut style = self.typing_style();
            style.apply(change);
            self.pending = Some(style);
        } else {
            self.remember();
            self.document.apply(range, change);
        }
    }

    /// The paragraph the caret is in, with its text's range.
    fn caret_paragraph(&self) -> Option<(Range<usize>, Paragraph)> {
        self.document
            .paragraphs()
            .find(|(range, _)| range.contains(&self.focus) || range.end == self.focus)
            .map(|(range, paragraph)| (range, *paragraph))
    }

    fn key(&mut self, key: &Key) {
        let text = self.document.text();
        let collapsed = self.anchor == self.focus;
        let Key { control, shift, .. } = *key;
        let vertical = matches!(key.name.as_str(), "ArrowUp" | "ArrowDown");
        if !vertical {
            self.column = None;
        }
        match key.name.as_str() {
            "Backspace" | "Delete" if !collapsed => self.delete_selection(),
            "Backspace" => match self.caret_paragraph() {
                // At a list item's or quotation's start, Backspace first makes it a plain paragraph.
                Some((range, paragraph)) if range.start == self.focus && paragraph.block != Block::Paragraph => {
                    self.remember();
                    self.document.toggle_block(range.clone(), paragraph.block);
                }
                _ => {
                    let to = if control {
                        word_before(text, self.focus)
                    } else {
                        char_before(text, self.focus)
                    };
                    self.delete_to(to);
                }
            },
            "Delete" => {
                let to = if control {
                    word_after(text, self.focus)
                } else {
                    char_after(text, self.focus)
                };
                self.delete_to(to);
            }
            "Enter" => match self.caret_paragraph() {
                // Enter on an empty list item ends the list.
                Some((range, paragraph)) if collapsed && range.is_empty() && paragraph.block != Block::Paragraph => {
                    self.remember();
                    self.document.toggle_block(range, paragraph.block);
                }
                _ => self.type_text("\n"),
            },
            "ArrowLeft" | "ArrowRight" => {
                let left = key.name == "ArrowLeft";
                let range = self.selection();
                let at = match (collapsed || shift, left, control) {
                    (false, true, _) => range.start,
                    (false, false, _) => range.end,
                    (true, true, true) => word_before(text, self.focus),
                    (true, true, false) => char_before(text, self.focus),
                    (true, false, true) => word_after(text, self.focus),
                    (true, false, false) => char_after(text, self.focus),
                };
                self.move_to(at, shift);
            }
            "ArrowUp" | "ArrowDown" => {
                let lines = if key.name == "ArrowUp" { -1 } else { 1 };
                let column = self
                    .column
                    .or_else(|| self.text.caret(self.focus).map(|area| points(area.x0)));
                let at = self.text.line_move(self.focus, lines, column.unwrap_or(PAD));
                self.move_to(at, shift);
                self.column = column;
            }
            "Home" | "End" => {
                let home = key.name == "Home";
                let at = if control {
                    if home { 0 } else { text.len() }
                } else {
                    let line = self.text.line_bounds(self.focus).unwrap_or(self.focus..self.focus);
                    if home { line.start } else { line.end }
                };
                self.move_to(at, shift);
            }
            "a" | "A" if control => (self.anchor, self.focus) = (0, text.len()),
            "b" | "B" if control => self.style(&Change::Toggle(Mark::Bold)),
            "i" | "I" if control => self.style(&Change::Toggle(Mark::Italic)),
            "u" | "U" if control => self.style(&Change::Toggle(Mark::Underline)),
            "z" | "Z" if control && shift => self.step(false),
            "z" | "Z" if control => self.step(true),
            "y" | "Y" if control => self.step(false),
            _ => {}
        }
    }

    /// Saves the state before an edit, for undo.
    fn remember(&mut self) {
        let snapshot = Snapshot {
            document: self.document.clone(),
            anchor: self.anchor,
            focus: self.focus,
        };
        self.undo.push(snapshot);
        if self.undo.len() > HISTORY {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Undoes the last edit (`back`) or redoes the last undone one.
    fn step(&mut self, back: bool) {
        let (from, to) = if back {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        let Some(snapshot) = from.pop() else { return };
        to.push(Snapshot {
            document: self.document.clone(),
            anchor: self.anchor,
            focus: self.focus,
        });
        (self.document, self.anchor, self.focus) = (snapshot.document, snapshot.anchor, snapshot.focus);
        self.pending = None;
    }

    /// The state the app reads, as JSON: `focus` (bumped by `presses`, so the app can take focus back to its
    /// hidden field), the HTML, whether the document is empty, the selected text (to copy) and the style at the
    /// caret, which the toolbar shows.
    pub(crate) fn state(&self, presses: u32) -> String {
        let style = self.typing_style();
        let paragraph = self
            .caret_paragraph()
            .map_or_else(Paragraph::default, |(_, paragraph)| paragraph);
        let block = match paragraph.block {
            Block::Paragraph => "paragraph",
            Block::Bullet => "bullet",
            Block::Ordered => "ordered",
            Block::Quote => "quote",
        };
        let align = match paragraph.align {
            Align::Start => "start",
            Align::Center => "center",
            Align::End => "end",
            Align::Justify => "justify",
        };
        let mut out = format!("{{\"focus\":{presses},\"html\":");
        json_string(&mut out, &self.document.to_html());
        let _ = write!(out, ",\"empty\":{},\"selected\":", self.document.text().is_empty());
        json_string(&mut out, &self.document.text()[self.selection()]);
        let _ = write!(
            out,
            ",\"bold\":{},\"italic\":{},\"underline\":{},\"strike\":{},\"block\":\"{block}\",\"align\":\"{align}\",\"size\":{}",
            style.bold,
            style.italic,
            style.underline,
            style.strike,
            style.size.unwrap_or(0),
        );
        for (name, value) in [
            ("color", style.color.map(|color| color.to_string())),
            ("background", style.background.map(|color| color.to_string())),
            ("family", style.family),
            ("link", style.link),
        ] {
            let _ = write!(out, ",\"{name}\":");
            json_string(&mut out, value.as_deref().unwrap_or(""));
        }
        out.push('}');
        out
    }
}

/// The size of the picture `url` holds, decoded into `pictures` for drawing; none when it is no picture.
fn decoded(pictures: &mut HashMap<String, ImageData>, url: &str) -> Option<(u32, u32)> {
    if let Some(pixels) = pictures.get(url) {
        return Some((pixels.width, pixels.height));
    }
    let picture = picture::decode(url)?;
    let size = (picture.width, picture.height);
    let pixels = ImageData {
        data: Blob::from(picture.rgba),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width: picture.width,
        height: picture.height,
    };
    pictures.insert(url.to_owned(), pixels);
    Some(size)
}

fn char_before(text: &str, at: usize) -> usize {
    text[..at].chars().next_back().map_or(0, |c| at - c.len_utf8())
}

fn char_after(text: &str, at: usize) -> usize {
    text[at..].chars().next().map_or(at, |c| at + c.len_utf8())
}

/// The start of the word before `at`, past the spaces before it; a line break just before is a word of its own.
fn word_before(text: &str, at: usize) -> usize {
    let before = &text[..at];
    if before.ends_with('\n') {
        return at - 1;
    }
    let trimmed = before.trim_end_matches(|c: char| c.is_whitespace() && c != '\n');
    trimmed
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8())
}

/// The end of the word after `at`, past the spaces after it.
fn word_after(text: &str, at: usize) -> usize {
    let rest = &text[at..];
    if rest.starts_with('\n') {
        return at + 1;
    }
    let skipped = rest.len() - rest.trim_start_matches(|c: char| c.is_whitespace() && c != '\n').len();
    let word = &rest[skipped..];
    at + skipped + word.find(char::is_whitespace).unwrap_or(word.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    static RUBIK: &[u8] = include_bytes!("../../assets/fonts/Rubik.ttf");

    fn editor() -> Editor {
        let mut editor = Editor::new(RUBIK);
        editor.resize(400.0, 200.0);
        editor
    }

    fn key(name: &str, control: bool, shift: bool) -> Command {
        Command::Key(Key {
            name: name.into(),
            control,
            shift,
            alt: false,
        })
    }

    fn typed(text: &str) -> Editor {
        let mut editor = editor();
        editor.command(Command::Insert(text.into()));
        editor
    }

    #[test]
    fn typing_inserts_at_the_caret() {
        let mut editor = typed("ac");
        editor.command(key("ArrowLeft", false, false));
        editor.command(Command::Insert("b".into()));
        assert_eq!(editor.document().text(), "abc");
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut editor = typed("um dois");
        editor.command(key("ArrowLeft", true, true));
        editor.command(Command::Insert("tres".into()));
        assert_eq!(editor.document().text(), "um tres");
    }

    #[test]
    fn backspace_deletes_the_character_before_an_accent_whole() {
        let mut editor = typed("olá");
        editor.command(key("Backspace", false, false));
        assert_eq!(editor.document().text(), "ol");
    }

    #[test]
    fn control_backspace_deletes_the_word_before() {
        let mut editor = typed("um dois");
        editor.command(key("Backspace", true, false));
        assert_eq!(editor.document().text(), "um ");
    }

    #[test]
    fn bold_with_nothing_selected_styles_what_is_typed_next() {
        let mut editor = typed("a");
        editor.command(key("b", true, false));
        editor.command(Command::Insert("b".into()));
        assert_eq!(editor.document().to_html(), "<div>a<b>b</b></div>");
    }

    #[test]
    fn select_all_then_italic_styles_everything() {
        let mut editor = typed("a\nb");
        editor.command(Command::SelectAll);
        editor.command(key("i", true, false));
        assert_eq!(editor.document().to_html(), "<div><i>a</i></div><div><i>b</i></div>");
    }

    #[test]
    fn enter_on_an_empty_list_item_ends_the_list() {
        let mut editor = typed("a");
        editor.command(Command::Block(Block::Bullet));
        editor.command(key("Enter", false, false));
        editor.command(key("Enter", false, false));
        assert_eq!(editor.document().to_html(), "<ul><li>a</li></ul><div><br></div>");
    }

    #[test]
    fn backspace_at_a_list_items_start_makes_it_a_paragraph() {
        let mut editor = typed("a");
        editor.command(Command::Block(Block::Bullet));
        editor.command(key("Home", false, false));
        editor.command(key("Backspace", false, false));
        assert_eq!(editor.document().to_html(), "<div>a</div>");
    }

    #[test]
    fn undo_restores_the_text_before_the_last_edit() {
        let mut editor = typed("a");
        editor.command(Command::Insert("b".into()));
        editor.command(key("z", true, false));
        assert_eq!(editor.document().text(), "a");
    }

    #[test]
    fn redo_brings_the_undone_edit_back() {
        let mut editor = typed("a");
        editor.command(Command::Insert("b".into()));
        editor.command(key("z", true, false));
        editor.command(key("z", true, true));
        assert_eq!(editor.document().text(), "ab");
    }

    #[test]
    fn a_preedit_is_drawn_but_not_in_the_document() {
        let mut editor = typed("a");
        editor.command(Command::Preedit("´".into()));
        assert_eq!((editor.document().text(), editor.drawn().text()), ("a", "a´"));
    }

    #[test]
    fn the_composed_text_replaces_the_preedit() {
        let mut editor = typed("a");
        editor.command(Command::Preedit("´".into()));
        editor.command(Command::Insert("é".into()));
        assert_eq!(editor.drawn().text(), "aé");
    }

    #[test]
    fn a_press_on_the_second_line_puts_the_caret_there() {
        let mut editor = typed("um\ndois");
        let top = editor.text.paragraphs[1].top;
        editor.press(PAD + 1.0, top + 2.0, false, 0.0);
        editor.command(Command::Insert("x".into()));
        assert_eq!(editor.document().text(), "um\nxdois");
    }

    #[test]
    fn a_second_press_at_the_same_place_selects_the_word() {
        let mut editor = typed("um dois tres");
        let top = editor.text.paragraphs[0].top;
        let x = editor.text.caret(5).map_or(0.0, |area| points(area.x0));
        editor.press(x, top + 2.0, false, 0.0);
        editor.press(x, top + 2.0, false, 100.0);
        editor.command(Command::Insert("x".into()));
        assert_eq!(editor.document().text(), "um x tres");
    }

    #[test]
    fn loading_replaces_the_document_and_forgets_its_history() {
        let mut editor = typed("velho");
        editor.load("novo\ntexto");
        editor.command(key("z", true, false));
        assert_eq!(editor.document().text(), "novo\ntexto");
    }

    #[test]
    fn loading_puts_the_caret_at_the_start() {
        let mut editor = typed("velho");
        editor.load("texto");
        editor.command(Command::Insert("x".into()));
        assert_eq!(editor.document().text(), "xtexto");
    }

    #[test]
    fn a_pasted_picture_goes_in_at_the_caret_with_its_size() {
        let mut editor = typed("ab");
        editor.command(key("ArrowLeft", false, false));
        editor.command(Command::Image(crate::picture::tests::PNG.into()));
        assert!(
            editor
                .document()
                .to_html()
                .contains(r#"width="2" height="1" alt="">b</div>"#)
        );
    }

    #[test]
    fn something_that_is_no_picture_changes_nothing() {
        let mut editor = typed("ab");
        editor.command(Command::Image("data:text/plain;base64,aGk=".into()));
        assert_eq!(editor.document().text(), "ab");
    }

    #[test]
    fn a_tall_picture_makes_its_line_tall() {
        let mut editor = typed("a");
        let before = editor.text.height();
        editor.command(Command::Image(crate::picture::tests::TALL.into()));
        assert!(editor.text.height() > before + 50.0);
    }

    #[test]
    fn the_state_names_the_caret_style() {
        let mut editor = typed("a");
        editor.command(Command::SelectAll);
        editor.command(key("b", true, false));
        assert!(editor.state(0).contains(r#""bold":true"#));
    }

    #[test]
    fn pasted_html_keeps_its_formatting_in_place_of_the_selection() {
        let mut editor = typed("abc");
        editor.command(key("ArrowLeft", false, true));
        editor.paste("x", Some("<b>x</b><i>y</i>"));
        assert_eq!(editor.document().to_html(), "<div>ab<b>x</b><i>y</i></div>");
    }

    #[test]
    fn a_paste_with_no_html_is_typed_as_text() {
        let mut editor = typed("ab");
        editor.paste("c\nd", None);
        assert_eq!(editor.document().text(), "abc\nd");
    }

    #[test]
    fn the_caret_lands_after_what_was_pasted() {
        let mut editor = typed("ab");
        editor.command(key("ArrowLeft", false, false));
        editor.paste("x", Some("<b>x</b>"));
        editor.command(Command::Insert("!".into()));
        assert_eq!(editor.document().text(), "ax!b");
    }

    #[test]
    fn a_picture_in_pasted_html_is_drawn() {
        let mut editor = typed("");
        let html = format!(r#"<img src="{}">"#, crate::picture::tests::PNG);
        editor.paste("", Some(&html));
        assert!(editor.pictures.contains_key(crate::picture::tests::PNG));
    }
}
