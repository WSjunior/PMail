//! The document written as a message's HTML body.

use std::fmt::Write as _;
use std::ops::Range;

use crate::Document;
use crate::document::Paragraph;
use crate::style::{Align, Block, Image, Style};

/// A quotation's opening tag, with the bar and indent Gmail gives one.
const QUOTE: &str = r#"<blockquote style="margin:0 0 0 0.8ex;border-left:1px solid #ccc;padding-left:1ex">"#;

/// Writes `document` as HTML the way webmail composes it: a `<div>` per line (a `<p>` would add the margins mail
/// clients give it, which the editor does not show), list items in one `<ul>` or `<ol>` per list, quoted lines in
/// one `<blockquote>` drawn as a bar. An empty line holds a `<br>` so it keeps its height.
pub(crate) fn write(document: &Document) -> String {
    let mut out = String::new();
    let mut open: Option<&str> = None;
    for (range, paragraph) in document.paragraphs() {
        let (container, element) = match paragraph.block {
            Block::Paragraph => (None, "div"),
            Block::Bullet => (Some("ul"), "li"),
            Block::Ordered => (Some("ol"), "li"),
            Block::Quote => (Some("blockquote"), "div"),
        };
        if open != container {
            if let Some(tag) = open {
                close(&mut out, tag);
            }
            match container {
                Some("blockquote") => out.push_str(QUOTE),
                Some(tag) => {
                    out.push('<');
                    out.push_str(tag);
                    out.push('>');
                }
                None => {}
            }
            open = container;
        }
        write_paragraph(&mut out, document, range, *paragraph, element);
    }
    if let Some(tag) = open {
        close(&mut out, tag);
    }
    out
}

fn write_paragraph(out: &mut String, document: &Document, range: Range<usize>, paragraph: Paragraph, element: &str) {
    out.push('<');
    out.push_str(element);
    let align = match paragraph.align {
        Align::Start => None,
        Align::Center => Some("center"),
        Align::End => Some("right"),
        Align::Justify => Some("justify"),
    };
    if let Some(align) = align {
        out.push_str(" style=\"text-align:");
        out.push_str(align);
        out.push('"');
    }
    out.push('>');
    if range.is_empty() {
        out.push_str("<br>");
    }
    for (part, style) in document.runs_in(range) {
        match &style.image {
            Some(image) => {
                for _ in document.text()[part].chars() {
                    write_image(out, image);
                }
            }
            None => styled(out, &document.text()[part], style),
        }
    }
    close(out, element);
}

/// An `<img>` with the picture's size, so a client lays the message out before it loads.
fn write_image(out: &mut String, image: &Image) {
    out.push_str("<img src=\"");
    escape(out, &image.source);
    let _ = write!(
        out,
        "\" width=\"{}\" height=\"{}\" alt=\"\">",
        image.width, image.height
    );
}

fn close(out: &mut String, tag: &str) {
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
}

/// Appends `text` inside the tags of `style`, outermost first: the link, the span of valued styles, then the marks.
fn styled(out: &mut String, text: &str, style: &Style) {
    if let Some(link) = &style.link {
        out.push_str("<a href=\"");
        escape(out, link);
        out.push_str("\">");
    }
    let css = css(style);
    if !css.is_empty() {
        out.push_str("<span style=\"");
        escape(out, &css);
        out.push_str("\">");
    }
    let tags: Vec<&str> = [
        (style.bold, "b"),
        (style.italic, "i"),
        (style.underline, "u"),
        (style.strike, "s"),
    ]
    .into_iter()
    .filter_map(|(on, tag)| on.then_some(tag))
    .collect();
    for tag in &tags {
        out.push('<');
        out.push_str(tag);
        out.push('>');
    }
    escape(out, text);
    for tag in tags.iter().rev() {
        close(out, tag);
    }
    if !css.is_empty() {
        close(out, "span");
    }
    if style.link.is_some() {
        close(out, "a");
    }
}

/// The CSS declarations of `style`'s values, `;`-separated, empty when it has none.
fn css(style: &Style) -> String {
    let mut declarations = Vec::new();
    if let Some(color) = style.color {
        declarations.push(format!("color:{color}"));
    }
    if let Some(color) = style.background {
        declarations.push(format!("background-color:{color}"));
    }
    if let Some(size) = style.size {
        declarations.push(format!("font-size:{size}px"));
    }
    if let Some(family) = &style.family {
        // A name in quotes, with nothing in it that could end them or the declaration.
        let name: String = family
            .chars()
            .filter(|c| !matches!(c, '\'' | '"' | ';' | '\\'))
            .collect();
        declarations.push(format!("font-family:'{name}'"));
    }
    declarations.join(";")
}

/// Appends `text` with the characters HTML gives meaning to written as entities.
fn escape(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}
