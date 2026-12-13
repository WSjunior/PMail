//! The reader's HTML: the body as Exchange answers it, its inline pictures, and the page the reading pane shows.

use pmail_ews::html;
use pmail_ews::soap::{self, Picture};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn attachment_reply_gives_the_file_with_its_bytes() {
    let file = soap::parse_file(&fixture("attachments.xml")).unwrap();
    assert_eq!(
        (file.name.as_str(), file.content.as_slice()),
        ("logo.png", b"\x89PNG\r\n\x1a\n".as_slice())
    );
}

#[test]
fn an_attachment_reply_without_a_file_is_an_error() {
    assert!(soap::parse_file(&fixture("refused.xml")).is_err());
}

#[test]
fn body_request_asks_for_the_html_body_and_its_attachments() {
    let xml = soap::get_body("AAMk-one");
    assert!(xml.contains("<t:BodyType>HTML</t:BodyType>"));
    assert!(xml.contains(r#"<t:FieldURI FieldURI="item:Body"/>"#));
    assert!(xml.contains(r#"<t:FieldURI FieldURI="item:Attachments"/>"#));
    assert!(xml.contains(r#"<t:ItemId Id="AAMk-one"/>"#));
}

#[test]
fn body_reply_gives_the_html() {
    let body = soap::parse_body(&fixture("body.xml")).unwrap();
    assert!(body.html.contains("<b>tudo</b>"));
}

#[test]
fn body_reply_names_only_the_inline_pictures() {
    let body = soap::parse_body(&fixture("body.xml")).unwrap();
    assert_eq!(body.inline, ["ATT-logo"]);
}

#[test]
fn attachment_reply_gives_each_picture_by_its_content_id() {
    let pictures = soap::parse_attachments(&fixture("attachments.xml")).unwrap();
    assert_eq!(
        pictures,
        [Picture {
            content_id: "logo@01".into(),
            content_type: "image/png".into(),
            content: "iVBORw0KGgo=".into(),
        }]
    );
}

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
