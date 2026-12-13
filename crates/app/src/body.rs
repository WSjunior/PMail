//! A message's HTML body, laid out with its own CSS by Blitz and painted on the CPU into an image GPUI shows.
//!
//! Mail HTML needs a browser's layout (tables, inline styles, fixed widths); gpui-kit's `TextView` drops the CSS, and
//! a child webview embeds only under X11 on Linux. Painting off the UI thread keeps the window responsive on long
//! newsletters.

use std::fmt::Write as _;
use std::sync::Arc;

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{DocumentConfig, FontContext};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use parley::fontique::Blob;

use crate::look;

/// A painted body, in device pixels, as opaque BGRA rows (the order GPUI's `RenderImage` expects).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Painted {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// Lays `html` out at `width` logical pixels and paints it at `scale` (the window's scale factor).
///
/// The image is as tall as the laid-out document, so the reader scrolls it like a page.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "pixel sizes are small and positive"
)]
pub fn paint(html: &str, width: f32, scale: f32) -> Painted {
    let device_width = (width * scale).round().max(1.) as u32;
    // The height only seeds the viewport: the document's own layout decides how tall the image is.
    let viewport = Viewport::new(device_width, 1, scale, ColorScheme::Light);
    let config = DocumentConfig {
        viewport: Some(viewport),
        font_ctx: Some(fonts()),
        ..Default::default()
    };
    let mut document = HtmlDocument::from_html(html, config);
    document.as_mut().resolve_at_time_origin();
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
    }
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
