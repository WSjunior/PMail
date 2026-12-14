//! The page the reading pane shows a message's HTML in, whatever account it came from.

use pmail_core::html::{self, Picture};

#[test]
fn the_page_keeps_formatting_links_and_styles() {
    let page = html::page(
        r#"<style>p { color: #333 }</style><p style="font-size:14px">Olá <b>tudo</b> <a href="https://example.com/a">Abrir</a></p>"#,
        &[],
    );
    assert!(page.contains("<b>tudo</b>"));
    assert!(page.contains(r#"href="https://example.com/a""#));
    assert!(page.contains("p { color: #333 }"));
    assert!(page.contains(r#"style="font-size:14px""#));
}

#[test]
fn the_page_drops_the_message_scripts_handlers_and_redirects() {
    let page = html::page(
        r#"<script>alert(1)</script><meta http-equiv="refresh" content="0;url=https://evil.example"><p onclick="steal()">x</p><a href="javascript:steal()">y</a><form action="https://evil.example"><input></form>"#,
        &[],
    );
    assert!(page.contains(">x</p>"));
    assert!(!page.contains("alert(1)"));
    assert!(!page.contains("refresh"));
    assert!(!page.contains("steal()"));
    assert!(!page.contains("evil.example"));
}

#[test]
fn the_page_leaves_out_the_message_title() {
    let page = html::page(
        "<html><head><title>App Store Connect</title></head><body><p>Hello</p></body></html>",
        &[],
    );
    assert!(!page.contains("App Store Connect"));
}

#[test]
fn the_page_shows_inline_pictures_from_their_attachments() {
    let picture = Picture {
        content_id: "logo@01".into(),
        content_type: "image/png".into(),
        content: "iVBORw0KGgo=".into(),
    };
    let page = html::page(r#"<img src="cid:logo@01">"#, &[picture]);
    assert!(page.contains(r#"src="data:image/png;base64,iVBORw0KGgo=""#));
}

#[test]
fn the_page_allows_only_its_own_script() {
    let page = html::page("<p>x</p>", &[]);
    assert!(page.contains("Content-Security-Policy"));
    assert!(page.contains("script-src 'nonce-"));
}

#[test]
fn a_data_url_carries_the_page_as_base64_html() {
    let url = html::data_url("<p>Olá</p>");
    assert_eq!(url, "data:text/html;charset=utf-8;base64,PHA+T2zDoTwvcD4=");
}

#[test]
fn escaped_text_carries_no_markup_and_no_control_characters() {
    assert_eq!(
        html::escape("a & <b> \"c\"\u{1}\td"),
        "a &amp; &lt;b&gt; &quot;c&quot;\td"
    );
}

#[test]
fn the_page_keeps_what_chooses_and_maps_a_picture() {
    let page = html::page(
        r##"<picture><source srcset="https://example.com/b.png 2x" media="(min-width:1px)" type="image/png"><img srcset="https://example.com/a.png 1x" usemap="#m"></picture><map name="m"><area shape="rect" coords="0,0,9,9" href="https://example.com/x"></map><video poster="https://example.com/p.png" width="20"></video>"##,
        &[],
    );
    for kept in [
        r#"<source srcset="https://example.com/b.png 2x" media="(min-width:1px)" type="image/png">"#,
        r#"srcset="https://example.com/a.png 1x""#,
        r##"usemap="#m""##,
        r#"<map name="m">"#,
        r#"poster="https://example.com/p.png""#,
    ] {
        assert!(page.contains(kept), "{kept} not in {page}");
    }
}
