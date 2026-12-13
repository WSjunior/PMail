//! The EWS requests the helper sends and what it reads from the replies, against replies shaped as Exchange 2016
//! writes them.

use pmail_ews::Error;
use pmail_ews::soap::{self, Outgoing};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn find_lists_the_inbox_newest_first_up_to_the_limit() {
    let xml = soap::find_inbox(25);
    assert!(xml.contains(r#"<t:DistinguishedFolderId Id="inbox"/>"#));
    assert!(xml.contains(r#"MaxEntriesReturned="25""#));
    assert!(xml.contains(r#"<t:FieldOrder Order="Descending"><t:FieldURI FieldURI="item:DateTimeReceived"/>"#));
}

#[test]
fn find_reply_gives_the_item_ids_in_order() {
    let ids = soap::parse_find(&fixture("find.xml")).unwrap();
    assert_eq!(ids, ["AAMk-one", "AAMk-two"]);
}

#[test]
fn get_items_asks_each_id_with_a_text_body() {
    let xml = soap::get_items(&["AAMk-one".into(), "a\"<b".into()]);
    assert!(xml.contains(r"<t:BodyType>Text</t:BodyType>"));
    assert!(xml.contains(r#"<t:ItemId Id="AAMk-one"/>"#));
    assert!(xml.contains(r#"<t:ItemId Id="a&quot;&lt;b"/>"#));
}

#[test]
fn items_reply_reads_sender_subject_body_and_flags() {
    let items = soap::parse_items(&fixture("items.xml")).unwrap();
    let first = &items[0];
    assert_eq!(first.id, "AAMk-one");
    assert_eq!(first.from_name, "Marina Costa");
    assert_eq!(first.from_address, "marina@example.com");
    assert_eq!(first.subject, "Proposta & contrato");
    assert_eq!(first.body, "Olá,\nsegue a proposta.");
    assert_eq!(first.preview, "Olá, segue a proposta.");
    assert!(first.unread);
    assert_eq!(first.received, "2026-12-12T12:42:05Z");
}

#[test]
fn items_reply_reads_the_first_attachment_with_its_size() {
    let items = soap::parse_items(&fixture("items.xml")).unwrap();
    assert_eq!(items[0].attachment, "Contrato-v3.pdf");
    assert_eq!(items[0].attachment_size, "284 KB");
    assert_eq!(items[1].attachment, "");
}

#[test]
fn an_exchange_internal_sender_address_is_left_out() {
    let items = soap::parse_items(&fixture("items.xml")).unwrap();
    assert_eq!(items[1].from_address, "");
    assert!(!items[1].unread);
}

#[test]
fn an_item_the_server_could_not_read_is_skipped() {
    assert_eq!(soap::parse_items(&fixture("items.xml")).unwrap().len(), 3);
}

#[test]
fn a_meeting_request_is_listed_with_the_messages() {
    let items = soap::parse_items(&fixture("items.xml")).unwrap();
    assert_eq!(
        (items[2].id.as_str(), items[2].subject.as_str()),
        ("AAMk-meet", "Reunião de planejamento")
    );
}

#[test]
fn an_inline_picture_is_not_the_attachment() {
    let items = soap::parse_items(&fixture("items.xml")).unwrap();
    assert_eq!(
        (items[2].attachment.as_str(), items[2].attachment_size.as_str()),
        ("Pauta.docx", "20 KB")
    );
}

#[test]
fn a_long_body_is_cut_with_an_ellipsis() {
    let long = "a".repeat(30_000);
    let xml = fixture("items.xml").replace("segue a proposta.</t:Body>", &format!("{long}</t:Body>"));
    let body = &soap::parse_items(&xml).unwrap()[0].body;
    assert_eq!(body.chars().count(), soap::BODY_LIMIT + 1);
    assert!(body.ends_with('…'));
}

#[test]
fn characters_xml_cannot_carry_are_dropped() {
    let xml = soap::send(&Outgoing {
        to: vec!["ana@example.com".into()],
        subject: "a\u{c}b\u{0}c".into(),
        ..Outgoing::default()
    });
    assert!(xml.contains("<t:Subject>abc</t:Subject>"));
}

#[test]
fn send_saves_a_copy_and_escapes_what_the_person_wrote() {
    let xml = soap::send(&Outgoing {
        to: vec!["ana@example.com".into()],
        cc: vec!["bia@example.com".into()],
        subject: "Teste <1> & 2".into(),
        html: "<div>Olá</div>".into(),
    });
    assert!(xml.contains(r#"MessageDisposition="SendAndSaveCopy""#));
    assert!(xml.contains(r#"<t:DistinguishedFolderId Id="sentitems"/>"#));
    assert!(xml.contains("<t:Subject>Teste &lt;1&gt; &amp; 2</t:Subject>"));
    assert!(xml.contains(r#"<t:Body BodyType="HTML">&lt;div&gt;Olá&lt;/div&gt;</t:Body>"#));
    assert!(xml.contains(
        "<t:ToRecipients><t:Mailbox><t:EmailAddress>ana@example.com</t:EmailAddress></t:Mailbox></t:ToRecipients>"
    ));
    assert!(xml.contains(
        "<t:CcRecipients><t:Mailbox><t:EmailAddress>bia@example.com</t:EmailAddress></t:Mailbox></t:CcRecipients>"
    ));
}

#[test]
fn send_without_copies_writes_no_cc_element() {
    let xml = soap::send(&Outgoing {
        to: vec!["ana@example.com".into()],
        ..Outgoing::default()
    });
    assert!(!xml.contains("CcRecipients"));
}

#[test]
fn created_reply_is_success() {
    assert!(soap::parse_created(&fixture("created.xml")).is_ok());
}

#[test]
fn refused_send_reports_the_server_message() {
    let error = soap::parse_created(&fixture("refused.xml")).unwrap_err();
    assert!(matches!(error, Error::Server(ref m) if m == "At least one recipient is not valid."));
}

#[test]
fn soap_fault_reports_its_fault_string() {
    let error = soap::parse_find(&fixture("fault.xml")).unwrap_err();
    assert!(matches!(error, Error::Server(ref m) if m == "The request failed schema validation."));
}

#[test]
fn a_preview_padded_with_invisible_characters_keeps_only_its_text() {
    let xml = fixture("items.xml").replace(
        "proposta.   </t:Preview>",
        "proposta. \u{200c} \u{34f}\u{ad} \u{200c}</t:Preview>",
    );
    assert_eq!(soap::parse_items(&xml).unwrap()[0].preview, "Olá, segue a proposta.");
}

#[test]
fn an_empty_preview_takes_the_visible_start_of_the_body() {
    let xml = fixture("items.xml");
    let (start, end) = (xml.find("<t:Preview>").unwrap(), xml.find("</t:Preview>").unwrap());
    let xml = format!(
        "{}<t:Preview></t:Preview>{}",
        &xml[..start],
        &xml[end + "</t:Preview>".len()..]
    )
    .replace(
        "<t:Body BodyType=\"Text\">Olá,",
        "<t:Body BodyType=\"Text\">\u{34f} \u{ad}\n\nOlá,",
    );
    assert!(xml.contains("<t:Preview></t:Preview>") && xml.contains("\u{ad}"));
    assert_eq!(soap::parse_items(&xml).unwrap()[0].preview, "Olá, segue a proposta.");
}
