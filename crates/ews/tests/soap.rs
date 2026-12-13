//! The EWS requests the helper sends and what it reads from the replies, against replies shaped as Exchange 2016
//! writes them.

use pmail_ews::Error;
use pmail_ews::soap::{self, Change, Outgoing, Place, Reference, Respond};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn find_lists_the_folder_newest_first_up_to_the_limit() {
    let xml = soap::find(&Place::Known("sentitems"), 25);
    assert!(xml.contains(r#"<t:DistinguishedFolderId Id="sentitems"/>"#));
    assert!(xml.contains(r#"MaxEntriesReturned="25""#));
    assert!(xml.contains(r#"<t:FieldOrder Order="Descending"><t:FieldURI FieldURI="item:DateTimeReceived"/>"#));
}

#[test]
fn find_reply_gives_the_item_ids_in_order() {
    let page = soap::parse_find(&fixture("find.xml")).unwrap();
    assert_eq!(page.ids, ["AAMk-one", "AAMk-two"]);
}

#[test]
fn find_reply_says_whether_older_messages_are_left() {
    assert!(soap::parse_find(&fixture("find.xml")).unwrap().more);
    let last = fixture("find.xml").replace(
        r#"IncludesLastItemInRange="false""#,
        r#"IncludesLastItemInRange="true""#,
    );
    assert!(!soap::parse_find(&last).unwrap().more);
}

#[test]
fn find_in_a_folder_found_by_name_names_its_id() {
    let xml = soap::find(&Place::Id("AQMk-archive"), 50);
    assert!(xml.contains(r#"<t:FolderId Id="AQMk-archive"/>"#));
}

#[test]
fn folder_lookup_asks_the_top_folders_for_the_name() {
    let xml = soap::find_folder("Archive");
    assert!(xml.contains(r#"<m:FindFolder Traversal="Shallow">"#));
    assert!(xml.contains(r#"<t:DistinguishedFolderId Id="msgfolderroot"/>"#));
    assert!(xml.contains(r#"<t:FieldURIOrConstant><t:Constant Value="Archive"/></t:FieldURIOrConstant>"#));
}

#[test]
fn folder_lookup_reply_gives_the_folder_id() {
    assert_eq!(
        soap::parse_folder(&fixture("folder.xml")).unwrap().as_deref(),
        Some("AQMk-archive")
    );
}

#[test]
fn folder_lookup_without_a_match_gives_none() {
    let none = fixture("folder.xml").replace(
        r#"<t:Folders><t:Folder><t:FolderId Id="AQMk-archive" ChangeKey="AQAA"/><t:DisplayName>Archive</t:DisplayName></t:Folder></t:Folders>"#,
        "<t:Folders/>",
    );
    assert!(none.contains("<t:Folders/>"));
    assert_eq!(soap::parse_folder(&none).unwrap(), None);
}

#[test]
fn marking_read_sets_is_read_on_each_message() {
    let xml = soap::update(&["AAMk-one".into(), "AAMk-two".into()], Change::Read(true));
    assert!(xml.contains(r#"ConflictResolution="AlwaysOverwrite""#));
    assert_eq!(xml.matches("<t:ItemChange>").count(), 2);
    assert!(xml.contains(r#"<t:ItemId Id="AAMk-two"/>"#));
    assert!(xml.contains(r#"<t:FieldURI FieldURI="message:IsRead"/><t:Message><t:IsRead>true</t:IsRead></t:Message>"#));
}

#[test]
fn flagging_sets_the_flag_status() {
    let on = soap::update(&["AAMk-one".into()], Change::Flag(true));
    assert!(on.contains(r#"<t:FieldURI FieldURI="item:Flag"/><t:Message><t:Flag><t:FlagStatus>Flagged</t:FlagStatus></t:Flag></t:Message>"#));
    let off = soap::update(&["AAMk-one".into()], Change::Flag(false));
    assert!(off.contains("<t:FlagStatus>NotFlagged</t:FlagStatus>"));
}

#[test]
fn moving_names_the_target_folder() {
    let xml = soap::move_items(&["AAMk-one".into()], &Place::Known("deleteditems"));
    assert!(xml.contains(r#"<m:ToFolderId><t:DistinguishedFolderId Id="deleteditems"/></m:ToFolderId>"#));
    assert!(xml.contains(r#"<m:ItemIds><t:ItemId Id="AAMk-one"/></m:ItemIds>"#));
}

#[test]
fn a_move_answers_each_message_with_its_new_id() {
    let moved = soap::parse_moved(&fixture("moved.xml"), &["AAMk-one".into(), "AAMk-two".into()]);
    assert_eq!(
        moved.ok(),
        Some(vec!["AAMk-one-moved".to_owned(), "AAMk-two".to_owned()])
    );
}

#[test]
fn a_refused_move_reports_why() {
    let refused = fixture("moved.xml").replacen(
        r#"<m:MoveItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode>"#,
        r#"<m:MoveItemResponseMessage ResponseClass="Error"><m:MessageText>O item não existe.</m:MessageText><m:ResponseCode>ErrorItemNotFound</m:ResponseCode>"#,
        1,
    );
    let error = soap::parse_moved(&refused, &["AAMk-one".into(), "AAMk-two".into()]).unwrap_err();
    assert!(matches!(error, Error::Server(ref m) if m == "O item não existe."));
}

#[test]
fn every_change_answered_is_success() {
    assert!(soap::parse_done(&fixture("updated.xml"), "UpdateItemResponseMessage").is_ok());
}

#[test]
fn one_refused_change_reports_why() {
    let refused = fixture("updated.xml").replacen(
        r#"<m:UpdateItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode>"#,
        r#"<m:UpdateItemResponseMessage ResponseClass="Error"><m:MessageText>O item não existe.</m:MessageText><m:ResponseCode>ErrorItemNotFound</m:ResponseCode>"#,
        1,
    );
    let error = soap::parse_done(&refused, "UpdateItemResponseMessage").unwrap_err();
    assert!(matches!(error, Error::Server(ref m) if m == "O item não existe."));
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
fn items_reply_reads_the_flag_and_the_first_recipient() {
    let items = soap::parse_items(&fixture("items.xml")).unwrap();
    assert!(items[0].flagged);
    assert!(!items[1].flagged);
    assert_eq!(items[0].to_name, "Waldir");
    assert_eq!(items[0].to_address, "eu@example.com");
}

#[test]
fn items_ask_the_flag_and_the_recipients() {
    let xml = soap::get_items(&["AAMk-one".into()]);
    assert!(xml.contains(r#"<t:FieldURI FieldURI="item:Flag"/>"#));
    assert!(xml.contains(r#"<t:FieldURI FieldURI="message:ToRecipients"/>"#));
}

#[test]
fn items_reply_reads_the_first_attachment_with_its_size() {
    let items = soap::parse_items(&fixture("items.xml")).unwrap();
    assert_eq!(items[0].attachment, "Contrato-v3.pdf");
    assert_eq!(items[0].attachment_size, "284 KB");
    assert_eq!(items[1].attachment, "");
}

#[test]
fn items_reply_keeps_the_id_the_attachment_is_fetched_by() {
    let items = soap::parse_items(&fixture("items.xml")).unwrap();
    let ids: Vec<_> = items.iter().map(|i| i.attachment_id.as_str()).collect();
    assert_eq!(ids, ["att-1", "", "att-pauta"]);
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
        reply_to: Vec::new(),
        reference: None,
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
fn the_identity_s_reply_to_goes_with_the_message() {
    let xml = soap::send(&Outgoing {
        to: vec!["ana@example.com".into()],
        reply_to: vec!["vendas@example.com".into()],
        ..Outgoing::default()
    });
    assert!(
        xml.contains(
            "</t:ToRecipients><t:ReplyTo><t:Mailbox><t:EmailAddress>vendas@example.com</t:EmailAddress></t:Mailbox></t:ReplyTo></t:Message>"
        ),
        "{xml}"
    );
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

fn reference(respond: Respond) -> Reference {
    Reference {
        respond,
        id: "AAMk-one".into(),
        change_key: "CQAA-one".into(),
    }
}

#[test]
fn the_original_is_asked_for_its_current_change_key() {
    let xml = soap::change_key("AAMk-one");
    assert!(xml.contains("<t:BaseShape>IdOnly</t:BaseShape>"));
    assert!(xml.contains(r#"<m:ItemIds><t:ItemId Id="AAMk-one"/></m:ItemIds>"#));
}

#[test]
fn the_change_key_is_read_from_the_reply() {
    assert_eq!(soap::parse_change_key(&fixture("items.xml")).unwrap(), "CQAA-one");
}

#[test]
fn a_reply_answers_the_original_in_its_conversation() {
    let message = Outgoing {
        to: vec!["marina@example.com".into()],
        subject: "Re: Proposta".into(),
        html: "<p>Combinado.</p>".into(),
        reference: Some(reference(Respond::Reply)),
        ..Outgoing::default()
    };
    let xml = soap::send(&message);
    assert!(xml.contains("<t:ReplyToItem><t:Subject>Re: Proposta</t:Subject><t:ToRecipients>"));
    assert!(xml.contains(r#"<t:ReferenceItemId Id="AAMk-one" ChangeKey="CQAA-one"/><t:NewBodyContent BodyType="HTML">&lt;p&gt;Combinado.&lt;/p&gt;</t:NewBodyContent></t:ReplyToItem>"#));
    assert!(!xml.contains("<t:Message>"));
}

#[test]
fn a_forward_carries_the_original_with_its_attachments() {
    let message = Outgoing {
        to: vec!["ana@example.com".into()],
        reference: Some(reference(Respond::Forward)),
        ..Outgoing::default()
    };
    assert!(soap::send(&message).contains("<t:ForwardItem>"));
    let all = Outgoing {
        reference: Some(reference(Respond::ReplyAll)),
        ..message
    };
    assert!(soap::send(&all).contains("<t:ReplyAllToItem>"));
}

#[test]
fn deleting_at_once_removes_the_messages_without_the_trash() {
    let xml = soap::delete_items(&["AAMk-one".into(), "AAMk-two".into()]);
    assert!(xml.contains(r#"<m:DeleteItem DeleteType="HardDelete">"#));
    assert!(xml.contains(r#"<t:ItemId Id="AAMk-one"/><t:ItemId Id="AAMk-two"/>"#));
}
