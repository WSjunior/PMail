//! A message's HTML body, laid out with its own CSS by Blitz and painted on the CPU into an image GPUI shows.
//!
//! Mail HTML needs a browser's layout (tables, inline styles, fixed widths); gpui-kit's `TextView` drops the CSS, and
//! a child webview embeds only under X11 on Linux. Painting off the UI thread keeps the window responsive on long
//! newsletters.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::sync::Arc;

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{BaseDocument, DocumentConfig, FontContext, local_name};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use parley::fontique::Blob;

use crate::look;

/// How far a wide body shrinks to fit the pane: below this its text is too small to read, so what is still wider is
/// cut at the pane's edge.
const MIN_FIT: f32 = 0.5;

/// A painted body, in device pixels, as opaque BGRA rows (the order GPUI's `RenderImage` expects).
#[derive(Debug, Clone, PartialEq)]
pub struct Painted {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    /// What the reader can follow, one area per line a link covers.
    pub links: Vec<Link>,
}

/// Where a link sits in a painted body, in logical pixels from its top left, and where it goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub href: String,
}

/// Lays `html` out at `width` logical pixels and paints it at `scale` (the window's scale factor).
///
/// The image is as tall as the laid-out document, so the reader scrolls it like a page. A body wider than `width`
/// (a newsletter's fixed 700px table) is laid out at its own width and shrunk to fit, as Apple Mail and Thunderbird
/// show it, instead of losing its right edge. Rules a mail keeps for phones never apply: see [`desktop_only`].
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "pixel sizes are small and positive"
)]
pub fn paint(html: &str, width: f32, scale: f32) -> Painted {
    let html = &desktop_only(html);
    let device_width = (width * scale).round().max(1.) as u32;
    let mut document = lay_out(html, device_width, scale);
    let wide = content_width(document.as_ref());
    // Logical pixels per CSS pixel. Half a pixel of slack: rounding alone must not shrink a body that fits.
    let fit = if wide > width + 0.5 {
        (width / wide).max(MIN_FIT)
    } else {
        1.
    };
    if fit < 1. {
        document = lay_out(html, device_width, scale * fit);
    }
    let links = links(document.as_ref(), fit);
    let scale = scale * fit;
    let height = document.as_ref().root_element().final_layout().size.height;
    let device_height = (height * scale).round().max(1.) as u32;
    let mut pixels = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| {
            blitz_paint::paint_scene(
                scene,
                document.as_mut(),
                f64::from(scale),
                device_width,
                device_height,
                0,
                0,
            );
        },
        device_width,
        device_height,
    );
    // The renderer leaves premultiplied RGBA over transparency: lay it on the white page mail is written for, and
    // swap red and blue into GPUI's order.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let [red, green, blue, alpha] = *pixel;
        let white = 255 - alpha;
        *pixel = [
            blue.saturating_add(white),
            green.saturating_add(white),
            red.saturating_add(white),
            255,
        ];
    }
    Painted {
        width: device_width,
        height: device_height,
        bgra: pixels,
        links,
    }
}

/// The links in `document` a reader may follow, one area per line box, at `ratio` logical pixels per CSS pixel.
///
/// Only the web and mail are followed: a `javascript:` or `file:` link in a message is not the reader's to run.
fn links(document: &BaseDocument, ratio: f32) -> Vec<Link> {
    let mut links = Vec::new();
    let mut pending = vec![document.root_element().id];
    while let Some(id) = pending.pop() {
        let Some(node) = document.get_node(id) else {
            continue;
        };
        if node.primary_styles().is_none() {
            continue;
        }
        pending.extend(node.children.iter().copied());
        let Some(element) = node.element_data() else {
            continue;
        };
        if element.name.local != local_name!("a") {
            continue;
        }
        let Some(href) = element
            .attr(local_name!("href"))
            .map(str::trim)
            .filter(|href| followable(href))
        else {
            continue;
        };
        #[expect(clippy::cast_possible_truncation, reason = "a body's coordinates fit an f32")]
        links.extend(document.node_client_rects(id).into_iter().map(|rect| Link {
            x: rect.x as f32 * ratio,
            y: rect.y as f32 * ratio,
            width: rect.width as f32 * ratio,
            height: rect.height as f32 * ratio,
            href: href.to_owned(),
        }));
    }
    links
}

fn followable(href: &str) -> bool {
    let href = href.to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| href.starts_with(scheme))
}

/// How far right the laid-out boxes reach, in CSS pixels.
///
/// The root's scroll width misses a table that overflows the full-width table around it, which is how mail centers
/// its fixed-width content. A box that clips its overflow (`overflow: hidden`) counts, but what it hides does not.
fn content_width(document: &BaseDocument) -> f32 {
    let mut right = 0_f32;
    let mut pending = vec![document.root_element().id];
    while let Some(id) = pending.pop() {
        let Some(node) = document.get_node(id) else {
            continue;
        };
        // Text lies inside its element's box, and an element without styles sits under `display: none`.
        if !node.is_element() || node.primary_styles().is_none() {
            continue;
        }
        right = right.max(node.absolute_position(0., 0.).x + node.final_layout().size.width);
        if taffy::CoreStyle::overflow(&node.layout_style()).x == taffy::Overflow::Visible {
            pending.extend(node.children.iter().copied());
        }
    }
    right
}

/// `html` with every `max-width` media query turned off, so a narrow reader pane gets the mail's desktop layout.
///
/// Responsive mail turns table cells into blocks for phones, and Blitz drops a table cell whose display is no longer
/// a cell, which left those bodies nearly blank. Desktop clients show the desktop layout and shrink it, as
/// [`paint`] does.
fn desktop_only(html: &str) -> Cow<'_, str> {
    // ASCII lowercasing keeps every byte where it was, so offsets found in `lower` cut `html` too.
    let lower = html.to_ascii_lowercase();
    let mut out = String::new();
    let mut copied = 0;
    let mut from = 0;
    while let Some(found) = lower[from..].find("@media") {
        let at = from + found;
        from = at + "@media".len();
        // A query runs to its block's brace; one that crosses markup or another rule is words about CSS.
        let Some(open) = lower[at..]
            .find(['{', '}', ';', '<', '>'])
            .filter(|&o| lower.as_bytes()[at + o] == b'{')
        else {
            continue;
        };
        let query = &lower[at..at + open];
        if query.contains("max-width") || query.contains("max-device-width") {
            out.push_str(&html[copied..at]);
            out.push_str("@media not all ");
            copied = at + open;
            from = copied;
        }
    }
    if copied == 0 {
        return Cow::Borrowed(html);
    }
    out.push_str(&html[copied..]);
    Cow::Owned(out)
}

/// `html` laid out in a page `device_width` pixels wide at `scale`.
fn lay_out(html: &str, device_width: u32, scale: f32) -> HtmlDocument {
    // The height only seeds the viewport: the document's own layout decides how tall the image is.
    let viewport = Viewport::new(device_width, 1, scale, ColorScheme::Light);
    let config = DocumentConfig {
        viewport: Some(viewport),
        font_ctx: Some(fonts()),
        ..Default::default()
    };
    let mut document = HtmlDocument::from_html(html, config);
    document.as_mut().resolve_at_time_origin();
    document
}

/// A plain-text body as the page [`paint`] lays out: one paragraph per blank-line-separated block, in the app's font.
#[must_use]
pub fn from_text(text: &str) -> String {
    let mut html = format!(
        "<body style=\"margin:0;font-family:{};font-size:14.5px;line-height:1.65;color:#253042;overflow-wrap:anywhere\">",
        look::TEXT
    );
    for block in text.split("\n\n") {
        html.push_str("<p style=\"margin:0 0 1em\">");
        for (i, line) in block.lines().enumerate() {
            if i > 0 {
                html.push_str("<br>");
            }
            escape_into(&mut html, line);
        }
        html.push_str("</p>");
    }
    html.push_str("</body>");
    html
}

fn escape_into(html: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            c => {
                let _ = html.write_char(c);
            }
        }
    }
}

/// The system's fonts plus the app's own, so a body that asks for Rubik gets it without it being installed. Blitz
/// registers its list-bullet font only in the context it builds itself, so this one carries it too.
fn fonts() -> FontContext {
    let mut fonts = FontContext::new();
    for font in std::iter::once(blitz_dom::BULLET_FONT).chain(look::FONTS) {
        fonts.collection.register_fonts(Blob::new(Arc::new(font)), None);
    }
    fonts
}
