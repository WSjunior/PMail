//! HTML another app put on the clipboard, read into a [`Document`]: the tags and inline CSS mail and web pages format
//! text with, read as loosely as a browser reads them. What the document has no room for (tables, margins, classes)
//! is left out, and its text kept.

use crate::document::{Document, Paragraph};
use crate::style::{Align, Block, Image, Rgb, Style};

/// The character an image stands on in the text.
const OBJECT: &str = "\u{fffc}";
/// The editor's own text size, which `em` and `%` sizes scale.
const SIZE: f32 = 14.0;

/// Reads `html` into a document. `image` gives a picture's size from its `src`, or none to leave it out.
pub(crate) fn read(html: &str, image: &mut dyn FnMut(&str) -> Option<(u32, u32)>) -> Document {
    let mut reader = Reader {
        document: Document::default(),
        image,
        open: Vec::new(),
        pending: String::new(),
        want: 0,
        space: false,
    };
    for token in Tokens(fragment(html)) {
        match token {
            Token::Text(text) => reader.text(&decode(text)),
            Token::Open(name, attributes) => reader.open(name, &attributes),
            Token::Close(name) => reader.close(&name),
        }
    }
    reader.finish()
}

/// The copied part of a page a browser put on the clipboard whole, between its fragment comments.
fn fragment(html: &str) -> &str {
    const START: &str = "<!--StartFragment-->";
    match (html.find(START), html.find("<!--EndFragment-->")) {
        (Some(start), Some(end)) if start + START.len() <= end => &html[start + START.len()..end],
        _ => html,
    }
}

/// An element still open, with what it gives the text inside it.
struct Element {
    name: String,
    style: Style,
    /// A list item's or a quotation's block.
    block: Option<Block>,
    align: Option<Align>,
    /// Whether whitespace inside is kept as written (`<pre>`).
    pre: bool,
    /// The line breaks it stands apart from its neighbours by, when it is a block.
    breaks: usize,
}

struct Reader<'a> {
    document: Document,
    image: &'a mut dyn FnMut(&str) -> Option<(u32, u32)>,
    open: Vec<Element>,
    /// Text in the current style not yet in the document.
    pending: String,
    /// The line breaks the next content stands after, from the blocks closed and opened since the last.
    want: usize,
    /// Whether the last character written is a space whitespace collapsed into.
    space: bool,
}

impl Reader<'_> {
    fn style(&self) -> Style {
        self.open.last().map_or_default(|e| e.style.clone())
    }

    fn pre(&self) -> bool {
        self.open.last().is_some_and(|e| e.pre)
    }

    fn text(&mut self, text: &str) {
        let pre = self.pre();
        for c in text.chars() {
            if pre && c == '\n' {
                self.line_break();
            } else if pre || !is_space(c) {
                self.put(c);
            } else if !self.space && !self.line_empty() && self.want == 0 {
                self.pending.push(' ');
                self.space = true;
            }
        }
    }

    fn put(&mut self, c: char) {
        self.begin();
        self.pending.push(c);
        self.space = false;
    }

    /// Ends the line here, as `<br>` does.
    fn line_break(&mut self) {
        self.begin();
        self.flush();
        let at = self.document.text().len();
        self.document.insert_styled(at, "\n", self.style());
        self.space = false;
    }

    /// Before content: the line breaks the blocks around it want, and the new line's paragraph style.
    fn begin(&mut self) {
        if self.want > 0 && !(self.document.text().is_empty() && self.pending.is_empty()) {
            self.flush();
            self.trim_space();
            let breaks = self.document.text().chars().rev().take_while(|&c| c == '\n').count();
            for _ in breaks..self.want {
                let at = self.document.text().len();
                self.document.insert_styled(at, "\n", Style::default());
            }
        }
        self.want = 0;
        if self.line_empty() {
            let paragraph = Paragraph {
                block: self.open.iter().rev().find_map(|e| e.block).unwrap_or_default(),
                align: self.open.iter().rev().find_map(|e| e.align).unwrap_or_default(),
            };
            self.document.set_last_paragraph(paragraph);
        }
    }

    fn line_empty(&self) -> bool {
        self.pending.is_empty() && self.document.text().chars().next_back().is_none_or(|c| c == '\n')
    }

    /// Writes the pending text, in the style it was read in.
    fn flush(&mut self) {
        if !self.pending.is_empty() {
            let at = self.document.text().len();
            let text = std::mem::take(&mut self.pending);
            self.document.insert_styled(at, &text, self.style());
        }
    }

    /// Drops the space whitespace collapsed into at a line's end.
    fn trim_space(&mut self) {
        if self.space {
            let end = self.document.text().len();
            self.document.delete(end - 1..end);
            self.space = false;
        }
    }

    fn open(&mut self, name: String, attributes: &[(String, String)]) {
        self.flush();
        match name.as_str() {
            "br" => return self.line_break(),
            "img" => return self.picture(attributes),
            "hr" => {
                self.want = self.want.max(1);
                return;
            }
            _ if VOID.contains(&name.as_str()) => return,
            _ => {}
        }
        self.close_implied(&name);
        let element = self.element(name, attributes);
        self.want = self.want.max(element.breaks);
        self.open.push(element);
    }

    /// Closes what a browser closes before `name` opens: a paragraph before a block, a list item before the next.
    fn close_implied(&mut self, name: &str) {
        if self.open.last().is_some_and(|e| e.name == "p") && BLOCKS.contains(&name) {
            self.close("p");
        }
        if name == "li" {
            let list = self.open.iter().rposition(|e| e.name == "ul" || e.name == "ol");
            if self.open.iter().rposition(|e| e.name == "li") > list {
                self.close("li");
            }
        }
    }

    fn element(&self, name: String, attributes: &[(String, String)]) -> Element {
        let parent = self.open.last();
        let mut style = self.style();
        let mut align = None;
        let attribute = |key: &str| attributes.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        match name.as_str() {
            "b" | "strong" => style.bold = true,
            "i" | "em" | "cite" | "var" | "dfn" | "address" => style.italic = true,
            "u" | "ins" => style.underline = true,
            "s" | "strike" | "del" => style.strike = true,
            "mark" => style.background = Some(Rgb(255, 255, 0)),
            "code" | "tt" | "kbd" | "samp" | "pre" => style.family = Some("Courier New".into()),
            "center" => align = Some(Align::Center),
            "a" => {
                if let Some(href) = attribute("href").filter(|h| is_link(h)) {
                    style.link = Some(href.trim().to_owned());
                }
            }
            "font" => {
                if let Some(rgb) = attribute("color").and_then(color) {
                    style.color = Some(rgb);
                }
                if let Some(face) = attribute("face").and_then(family) {
                    style.family = Some(face);
                }
                if let Some(size) = attribute("size").and_then(font_size) {
                    style.size = Some(size);
                }
            }
            heading if heading.len() == 2 && heading.starts_with('h') => {
                style.bold = true;
                style.size = match heading {
                    "h1" => Some(28),
                    "h2" => Some(21),
                    "h3" => Some(16),
                    _ => style.size,
                };
            }
            _ => {}
        }
        if let Some(value) = attribute("align") {
            align = alignment(value).or(align);
        }
        if let Some(css) = attribute("style") {
            for (property, value) in declarations(css) {
                if property == "text-align" {
                    align = alignment(&value).or(align);
                } else {
                    apply(&mut style, &property, &value);
                }
            }
        }
        let block = match name.as_str() {
            "li" => Some(
                if self
                    .open
                    .iter()
                    .rev()
                    .find(|e| e.name == "ul" || e.name == "ol")
                    .is_some_and(|e| e.name == "ol")
                {
                    Block::Ordered
                } else {
                    Block::Bullet
                },
            ),
            "blockquote" => Some(Block::Quote),
            _ => None,
        };
        let in_item = self.open.iter().any(|e| e.name == "li");
        let spaced = (name == "p" || (name.len() == 2 && name.starts_with('h') && name != "hr")) && !in_item;
        // Outlook's paragraphs set their margins to none in a style sheet the clipboard keeps out of the fragment.
        let flat = attribute("class").is_some_and(|c| c.contains("MsoNormal"));
        let breaks = if !BLOCKS.contains(&name.as_str()) {
            0
        } else if spaced && !flat {
            2
        } else {
            1
        };
        Element {
            pre: name == "pre" || parent.is_some_and(|p| p.pre),
            name,
            style,
            block,
            align,
            breaks,
        }
    }

    fn close(&mut self, name: &str) {
        self.flush();
        let Some(index) = self.open.iter().rposition(|e| e.name == name) else {
            return;
        };
        for element in self.open.drain(index..) {
            self.want = self.want.max(element.breaks);
        }
    }

    fn picture(&mut self, attributes: &[(String, String)]) {
        let Some(source) = attributes.iter().find(|(k, _)| k == "src").map(|(_, v)| v.trim()) else {
            return;
        };
        let Some((width, height)) = (self.image)(source) else {
            return;
        };
        self.begin();
        self.flush();
        let mut style = self.style();
        style.image = Some(Image {
            source: source.to_owned(),
            width,
            height,
        });
        let at = self.document.text().len();
        self.document.insert_styled(at, OBJECT, style);
        self.space = false;
    }

    fn finish(mut self) -> Document {
        self.flush();
        self.trim_space();
        self.document
    }
}

/// Elements that set their content apart on lines of its own.
const BLOCKS: &[&str] = &[
    "p",
    "div",
    "li",
    "ul",
    "ol",
    "blockquote",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "pre",
    "table",
    "tr",
    "section",
    "article",
    "header",
    "footer",
    "nav",
    "aside",
    "main",
    "figure",
    "figcaption",
    "address",
    "center",
    "dl",
    "dt",
    "dd",
    "form",
    "fieldset",
    "details",
    "summary",
    "caption",
];

/// Elements with no content and no closing tag.
const VOID: &[&str] = &[
    "area", "base", "col", "embed", "input", "link", "meta", "param", "source", "track", "wbr",
];

/// Elements whose content is not text: skipped to their closing tag.
const RAW: &[&str] = &["script", "style", "title", "template", "noscript"];

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}')
}

fn is_link(href: &str) -> bool {
    let href = href.trim().to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| href.starts_with(scheme))
}

/// A `style` attribute's declarations, each property lowercased and `!important` dropped.
fn declarations(css: &str) -> impl Iterator<Item = (String, String)> + '_ {
    css.split(';').filter_map(|declaration| {
        let (property, value) = declaration.split_once(':')?;
        let value = value.trim();
        let value = value.strip_suffix("!important").unwrap_or(value).trim();
        Some((property.trim().to_ascii_lowercase(), value.to_owned()))
    })
}

/// Applies one CSS declaration to `style`. Values the document has no room for leave it as it was.
fn apply(style: &mut Style, property: &str, value: &str) {
    let lower = value.to_ascii_lowercase();
    match property {
        "font-weight" => match lower.as_str() {
            "bold" | "bolder" => style.bold = true,
            "normal" | "lighter" => style.bold = false,
            number => {
                if let Ok(weight) = number.parse::<u16>() {
                    style.bold = weight >= 600;
                }
            }
        },
        "font-style" => match lower.as_str() {
            "italic" | "oblique" => style.italic = true,
            "normal" => style.italic = false,
            _ => {}
        },
        "text-decoration" | "text-decoration-line" => {
            if lower.contains("none") {
                style.underline = false;
                style.strike = false;
            }
            if lower.contains("underline") {
                style.underline = true;
            }
            if lower.contains("line-through") {
                style.strike = true;
            }
        }
        "color" => {
            if let Some(rgb) = color(&lower) {
                style.color = Some(rgb);
            }
        }
        "background-color" | "background" => {
            if let Some(rgb) = color(&lower).or_else(|| lower.split_whitespace().find_map(color)) {
                style.background = Some(rgb);
            }
        }
        "font-size" => {
            if let Some(size) = css_size(&lower, style.size.map_or(SIZE, f32::from)) {
                style.size = Some(size);
            }
        }
        "font-family" => {
            if let Some(name) = family(value) {
                style.family = Some(name);
            }
        }
        _ => {}
    }
}

fn alignment(value: &str) -> Option<Align> {
    match value.trim().to_ascii_lowercase().as_str() {
        "left" | "start" => Some(Align::Start),
        "center" | "middle" => Some(Align::Center),
        "right" | "end" => Some(Align::End),
        "justify" => Some(Align::Justify),
        _ => None,
    }
}

/// A CSS color, or none for one that shows nothing of its own (`transparent`, `inherit`) or is not understood.
fn color(value: &str) -> Option<Rgb> {
    let value = value.trim().to_ascii_lowercase();
    if let Some(hex) = value.strip_prefix('#') {
        return hex_color(hex);
    }
    if let Some(inside) = value.strip_prefix("rgba(").or_else(|| value.strip_prefix("rgb(")) {
        let inside = inside.strip_suffix(')')?;
        let parts: Vec<&str> = inside.split([',', ' ', '/']).filter(|p| !p.is_empty()).collect();
        let channel = |part: &str| -> Option<u8> {
            let number: f32 = part
                .strip_suffix('%')
                .map_or_else(|| part.parse().ok(), |p| p.parse::<f32>().ok().map(|n| n * 2.55))?;
            Some(byte(number))
        };
        if let Some(alpha) = parts.get(3) {
            let alpha: f32 = alpha
                .strip_suffix('%')
                .map_or_else(|| alpha.parse().ok(), |a| a.parse::<f32>().ok().map(|n| n / 100.0))?;
            if alpha == 0.0 {
                return None;
            }
        }
        return Some(Rgb(
            channel(parts.first()?)?,
            channel(parts.get(1)?)?,
            channel(parts.get(2)?)?,
        ));
    }
    let named = match value.as_str() {
        "black" | "windowtext" => Rgb(0, 0, 0),
        "white" => Rgb(255, 255, 255),
        "red" => Rgb(255, 0, 0),
        "green" => Rgb(0, 128, 0),
        "lime" => Rgb(0, 255, 0),
        "blue" => Rgb(0, 0, 255),
        "yellow" => Rgb(255, 255, 0),
        "orange" => Rgb(255, 165, 0),
        "purple" => Rgb(128, 0, 128),
        "fuchsia" | "magenta" => Rgb(255, 0, 255),
        "aqua" | "cyan" => Rgb(0, 255, 255),
        "teal" => Rgb(0, 128, 128),
        "navy" => Rgb(0, 0, 128),
        "maroon" => Rgb(128, 0, 0),
        "olive" => Rgb(128, 128, 0),
        "gray" | "grey" => Rgb(128, 128, 128),
        "silver" => Rgb(192, 192, 192),
        _ => return None,
    };
    Some(named)
}

fn hex_color(hex: &str) -> Option<Rgb> {
    let digit = |i: usize| u8::from_str_radix(hex.get(i..=i)?, 16).ok();
    let pair = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    match hex.len() {
        3 | 4 => {
            if hex.len() == 4 && digit(3)? == 0 {
                return None;
            }
            Some(Rgb(digit(0)? * 17, digit(1)? * 17, digit(2)? * 17))
        }
        6 | 8 => {
            if hex.len() == 8 && pair(6)? == 0 {
                return None;
            }
            Some(Rgb(pair(0)?, pair(2)?, pair(4)?))
        }
        _ => None,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to a byte first"
)]
fn byte(number: f32) -> u8 {
    number.round().clamp(0.0, 255.0) as u8
}

/// A CSS `font-size` in pixels; `em` and `%` scale `parent`.
fn css_size(value: &str, parent: f32) -> Option<u16> {
    let number = |suffix: &str| value.strip_suffix(suffix).and_then(|n| n.trim().parse::<f32>().ok());
    let pixels = match value {
        "xx-small" => 9.0,
        "x-small" => 10.0,
        "small" => 13.0,
        "medium" => 16.0,
        "large" => 18.0,
        "x-large" => 24.0,
        "xx-large" => 32.0,
        _ => {
            if let Some(px) = number("px") {
                px
            } else if let Some(pt) = number("pt") {
                pt * 4.0 / 3.0
            } else if let Some(em) = number("rem").or_else(|| number("em")) {
                em * parent
            } else {
                number("%")? * parent / 100.0
            }
        }
    };
    Some(pixels_to_size(pixels))
}

/// `<font size>`, 1 to 7, in pixels; 3 is the text's own size.
fn font_size(value: &str) -> Option<u16> {
    match value.trim() {
        "1" => Some(10),
        "2" => Some(12),
        "4" => Some(18),
        "5" => Some(24),
        "6" => Some(32),
        "7" => Some(48),
        _ => None,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to a font size first"
)]
fn pixels_to_size(pixels: f32) -> u16 {
    pixels.round().clamp(6.0, 96.0) as u16
}

/// The first family a `font-family` list names that is a font's own name, not a generic one.
fn family(value: &str) -> Option<String> {
    const GENERIC: &[&str] = &[
        "serif",
        "sans-serif",
        "monospace",
        "cursive",
        "fantasy",
        "system-ui",
        "ui-sans-serif",
        "ui-serif",
        "ui-monospace",
        "inherit",
        "initial",
        "unset",
        "blinkmacsystemfont",
    ];
    value
        .split(',')
        .map(|name| name.trim().trim_matches(['\'', '"']).trim())
        .find(|name| {
            !name.is_empty() && !name.starts_with('-') && !GENERIC.contains(&name.to_ascii_lowercase().as_str())
        })
        .map(str::to_owned)
}

/// HTML's character references decoded; one it does not know stays as written.
fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let reference = rest[1..].find(';').filter(|&end| end <= 32).map(|end| &rest[1..=end]);
        if let Some((name, c)) = reference.and_then(|name| Some((name, character(name)?))) {
            out.push(c);
            rest = &rest[name.len() + 2..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// The character a reference's name (between `&` and `;`) stands for.
fn character(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(code).filter(|&c| c != '\0');
    }
    let simple = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "ndash" => '\u{2013}',
        "mdash" => '\u{2014}',
        "hellip" => '\u{2026}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "sbquo" => '\u{201a}',
        "ldquo" => '\u{201c}',
        "rdquo" => '\u{201d}',
        "bdquo" => '\u{201e}',
        "bull" => '\u{2022}',
        "middot" => '\u{b7}',
        "copy" => '\u{a9}',
        "reg" => '\u{ae}',
        "trade" => '\u{2122}',
        "euro" => '\u{20ac}',
        "pound" => '\u{a3}',
        "cent" => '\u{a2}',
        "yen" => '\u{a5}',
        "laquo" => '\u{ab}',
        "raquo" => '\u{bb}',
        "deg" => '\u{b0}',
        "plusmn" => '\u{b1}',
        "times" => '\u{d7}',
        "divide" => '\u{f7}',
        "sect" => '\u{a7}',
        "para" => '\u{b6}',
        "ordf" => '\u{aa}',
        "ordm" => '\u{ba}',
        "iexcl" => '\u{a1}',
        "iquest" => '\u{bf}',
        "shy" => '\u{ad}',
        "szlig" => '\u{df}',
        "zwj" => '\u{200d}',
        "zwnj" => '\u{200c}',
        _ => return latin(name),
    };
    Some(simple)
}

/// Latin-1's accented letters: `&atilde;` and the like.
fn latin(name: &str) -> Option<char> {
    const MARKS: [(&str, &str, &str); 6] = [
        ("grave", "AEIOU", "\u{c0}\u{c8}\u{cc}\u{d2}\u{d9}"),
        ("acute", "AEIOUY", "\u{c1}\u{c9}\u{cd}\u{d3}\u{da}\u{dd}"),
        ("circ", "AEIOU", "\u{c2}\u{ca}\u{ce}\u{d4}\u{db}"),
        ("tilde", "ANO", "\u{c3}\u{d1}\u{d5}"),
        ("uml", "AEIOUY", "\u{c4}\u{cb}\u{cf}\u{d6}\u{dc}\u{178}"),
        ("cedil", "C", "\u{c7}"),
    ];
    let mut chars = name.chars();
    let letter = chars.next()?;
    let mark = chars.as_str();
    let (_, letters, accented) = MARKS.iter().find(|(m, _, _)| *m == mark)?;
    let index = letters.find(letter.to_ascii_uppercase())?;
    let upper = accented.chars().nth(index)?;
    if letter.is_ascii_uppercase() {
        Some(upper)
    } else if upper == '\u{178}' {
        Some('\u{ff}')
    } else {
        upper.to_lowercase().next()
    }
}

enum Token<'a> {
    Text(&'a str),
    Open(String, Vec<(String, String)>),
    Close(String),
}

/// HTML's tokens, read as leniently as a browser reads them: a `<` that starts no tag is text, comments and
/// declarations are skipped, and the content of [`RAW`] elements is skipped with them.
struct Tokens<'a>(&'a str);

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let rest = self.0;
            if rest.is_empty() {
                return None;
            }
            if !rest.starts_with('<') {
                let end = rest.find('<').unwrap_or(rest.len());
                self.0 = &rest[end..];
                return Some(Token::Text(&rest[..end]));
            }
            if let Some(comment) = rest.strip_prefix("<!--") {
                self.0 = comment.find("-->").map_or("", |end| &comment[end + 3..]);
                continue;
            }
            if rest.starts_with("<!") || rest.starts_with("<?") {
                self.0 = rest.find('>').map_or("", |end| &rest[end + 1..]);
                continue;
            }
            if let Some(closing) = rest.strip_prefix("</") {
                let end = closing.find('>').unwrap_or(closing.len());
                let name = tag_name(&closing[..end]);
                self.0 = closing.get(end + 1..).unwrap_or("");
                if name.is_empty() {
                    continue;
                }
                return Some(Token::Close(name));
            }
            if !rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                self.0 = &rest[1..];
                return Some(Token::Text("<"));
            }
            let (name, attributes, after) = open_tag(&rest[1..]);
            self.0 = after;
            if RAW.contains(&name.as_str()) {
                self.0 = skip_raw(after, &name);
                continue;
            }
            return Some(Token::Open(name, attributes));
        }
    }
}

fn tag_name(text: &str) -> String {
    text.trim_start()
        .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// An opening tag after its `<`: its name, its attributes and the text after its `>`.
fn open_tag(text: &str) -> (String, Vec<(String, String)>, &str) {
    let name_end = text
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(text.len());
    let name = text[..name_end].to_ascii_lowercase();
    let mut rest = &text[name_end..];
    let mut attributes = Vec::new();
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if rest.is_empty() {
            return (name, attributes, "");
        }
        if let Some(after) = rest.strip_prefix('>') {
            return (name, attributes, after);
        }
        let key_end = rest
            .find(|c: char| c.is_whitespace() || c == '=' || c == '>' || c == '/')
            .unwrap_or(rest.len())
            .max(1);
        let key = rest[..key_end].to_ascii_lowercase();
        rest = rest[key_end..].trim_start();
        let value = if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let (value, next) = if let Some(quote) = after.chars().next().filter(|&c| c == '"' || c == '\'') {
                let inside = &after[1..];
                let end = inside.find(quote).unwrap_or(inside.len());
                (&inside[..end], inside.get(end + 1..).unwrap_or(""))
            } else {
                let end = after
                    .find(|c: char| c.is_whitespace() || c == '>')
                    .unwrap_or(after.len());
                (&after[..end], &after[end..])
            };
            rest = next;
            decode(value)
        } else {
            String::new()
        };
        attributes.push((key, value));
    }
}

/// The text after a raw element's closing tag.
fn skip_raw<'a>(text: &'a str, name: &str) -> &'a str {
    let lower = text.to_ascii_lowercase();
    let closing = format!("</{name}");
    lower
        .find(&closing)
        .and_then(|start| text[start..].find('>').map(|end| &text[start + end + 1..]))
        .unwrap_or("")
}
