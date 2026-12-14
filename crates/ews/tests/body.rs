//! The reader's HTML as Exchange answers it: the body and its inline pictures.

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
