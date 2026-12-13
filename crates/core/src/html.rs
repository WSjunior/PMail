//! The page the reading pane shows a message in.
//!
//! The message's HTML is cleaned with ammonia: formatting, tables, `<style>` blocks, inline styles, pictures and
//! links stay; scripts, event handlers, forms, frames and `<meta>` redirects go. The page then forbids every script
//! but its own (a Content-Security-Policy with a nonce), and the reading pane shows it in a sandboxed frame without
//! the app's origin. Its one script hands a pressed link to the app, which opens it in the browser, so the frame
//! never navigates away from the message.

use std::sync::LazyLock;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

/// An inline picture: what `cid:` names it by, its type and its bytes in base64.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picture {
    pub content_id: String,
    pub content_type: String,
    pub content: String,
}

/// The nonce the page's own script carries; the cleaned message has no script to carry it.
const NONCE: &str = "pmail-reader";

/// How the page reads before the message's own styles: the reading pane's margins and type, and pictures and
/// tables no wider than the pane.
const BASE_STYLE: &str = "html{background:#fff}body{margin:0;padding:4px 46px 40px;\
font:14.5px/1.6 system-ui,-apple-system,'Segoe UI',Roboto,sans-serif;color:#253042;overflow-wrap:anywhere}\
img{max-width:100%;height:auto}a{color:#2f6bff}pre{white-space:pre-wrap}";

/// A pressed link goes to the app as `open:<url>`; a link within the message (`#…`) scrolls as usual.
const LINK_SCRIPT: &str = "document.addEventListener('click',function(e){\
var a=e.target.closest&&e.target.closest('a[href]');if(!a)return;\
if((a.getAttribute('href')||'').charAt(0)==='#')return;e.preventDefault();\
if(/^(https?|mailto|tel):/i.test(a.href))parent.postMessage('open:'+a.href,'*');},true);";

static CLEANER: LazyLock<ammonia::Builder<'static>> = LazyLock::new(|| {
    let mut cleaner = ammonia::Builder::default();
    cleaner
        .add_tags([
            "style", "font", "center", "big", "small", "u", "s", "strike", "picture", "source", "video",
        ])
        // What picks a picture's file (`srcset`, a `<picture>`'s sources), a video's still and an image map: the
        // reading pane shows each as a browser does.
        .add_tag_attributes("img", ["srcset", "usemap"])
        .add_tag_attributes("source", ["srcset", "media", "type"])
        .add_tag_attributes("video", ["poster"])
        .add_tag_attributes("map", ["name"])
        .rm_clean_content_tags(["style"])
        // The title would read as the first line of the message.
        .add_clean_content_tags(["title"])
        .add_generic_attributes([
            "style",
            "class",
            "id",
            "align",
            "valign",
            "width",
            "height",
            "bgcolor",
            "background",
            "border",
            "cellpadding",
            "cellspacing",
            "color",
            "face",
            "size",
            "dir",
            "role",
        ])
        .add_url_schemes(["data"])
        .strip_comments(true);
    cleaner
});

/// The message's HTML as a page of its own, its `cid:` pictures drawn from `pictures`.
#[must_use]
pub fn page(html: &str, pictures: &[Picture]) -> String {
    let html = pictures.iter().fold(html.to_owned(), |html, p| {
        html.replace(
            &format!("cid:{}", p.content_id),
            &format!("data:{};base64,{}", p.content_type, p.content),
        )
    });
    let clean = CLEANER.clean(&html).to_string();
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data: http: https:; style-src 'unsafe-inline' http: https:; font-src data: http: https:; script-src 'nonce-{NONCE}'"><meta name="viewport" content="width=device-width, initial-scale=1"><style>{BASE_STYLE}</style></head><body>{clean}<script nonce="{NONCE}">{LINK_SCRIPT}</script></body></html>"#
    )
}

/// The page as a `data:` URL the reading pane's frame loads.
#[must_use]
pub fn data_url(page: &str) -> String {
    format!("data:text/html;charset=utf-8;base64,{}", STANDARD.encode(page))
}

/// Text as XML and HTML write it, in content and in quoted attribute values: `&`, `<`, `>` and `"` escaped, and
/// control characters other than tab and line breaks dropped, since XML 1.0 cannot carry them.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}
