//! Opening a message: one `GetItem` brings the body the reader shows, the recipients the sync could not give and
//! the files the person was sent.

use pmail_core::Attachment;
use pmail_ews::client::Client;
use pmail_ews::{Error, open};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn opening_asks_for_the_html_body_attachments_and_recipients() {
    let xml = open::get_message("AAMk-one");
    assert!(xml.contains("<t:BodyType>HTML</t:BodyType>"));
    for field in [
        "item:Body",
        "item:Attachments",
        "message:ToRecipients",
        "message:CcRecipients",
        "message:ReplyTo",
    ] {
        assert!(xml.contains(&format!(r#"<t:FieldURI FieldURI="{field}"/>"#)), "{field}");
    }
    assert!(xml.contains(r#"<t:ItemId Id="AAMk-one"/>"#));
}

#[test]
fn the_recipients_are_comma_separated_addresses() {
    let (opened, _) = open::parse_message(&fixture("open.xml")).unwrap();
    assert_eq!(opened.to, "ana@example.com, bruno@example.com");
    // An Exchange-internal address means nothing outside the server.
    assert_eq!(opened.cc, "carla@example.com");
    assert_eq!(opened.reply_to, "respostas@example.com");
}

#[test]
fn the_attachments_are_the_files_not_shown_in_the_body() {
    let (opened, _) = open::parse_message(&fixture("open.xml")).unwrap();
    assert_eq!(
        opened.attachments,
        [
            Attachment {
                id: "ATT-pdf".into(),
                name: "contrato.pdf".into(),
                size: "88 KB".into(),
            },
            Attachment {
                id: "ATT-foto".into(),
                name: "foto.jpg".into(),
                size: "2,0 MB".into(),
            },
        ]
    );
}

#[test]
fn the_pictures_the_body_shows_are_fetched_to_inline_them() {
    let (_, inline) = open::parse_message(&fixture("open.xml")).unwrap();
    assert_eq!(inline, ["ATT-logo", "ATT-sig", "ATT-foto"]);
}

#[test]
fn the_client_opens_a_message_as_the_reader_page_with_its_pictures_inlined() {
    let client = Client::with_transport(|soap: &str| {
        if soap.contains("<m:GetItem>") {
            Ok(fixture("open.xml"))
        } else if soap.contains("<m:GetAttachment>") {
            assert!(soap.contains(r#"<t:AttachmentId Id="ATT-logo"/>"#));
            Ok(fixture("attachments.xml"))
        } else {
            Err(Error::Http("unexpected request".into()))
        }
    });
    let opened = client.open("AAMk-one").unwrap();
    assert!(opened.html.contains("<b>tudo</b>"));
    assert!(opened.html.contains("data:image/png;base64,iVBORw0KGgo="));
    assert_eq!(opened.to, "ana@example.com, bruno@example.com");
    assert_eq!(opened.attachments.len(), 2);
}

#[test]
fn a_message_gone_from_the_server_cannot_be_opened() {
    assert!(matches!(
        open::parse_message(&fixture("item-gone.xml")),
        Err(Error::Server(m)) if m.contains("not found")
    ));
}

fn origin_reply(from: &str) -> String {
    format!(
        r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><m:GetItemResponse xmlns:m="http://schemas.microsoft.com/exchange/services/2006/messages" xmlns:t="http://schemas.microsoft.com/exchange/services/2006/types"><m:ResponseMessages><m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Message><t:InternetMessageHeaders><t:InternetMessageHeader HeaderName="Received">from relay</t:InternetMessageHeader><t:InternetMessageHeader HeaderName="X-MS-Exchange-Organization-SenderIdResult">Pass</t:InternetMessageHeader><t:InternetMessageHeader HeaderName="X-MS-Exchange-Organization-PRD">example.com</t:InternetMessageHeader></t:InternetMessageHeaders><t:ExtendedProperty><t:ExtendedFieldURI PropertyTag="0x5d02" PropertyType="String"/><t:Value>dani@example.com</t:Value></t:ExtendedProperty><t:ToRecipients><t:Mailbox><t:Name>Ana</t:Name><t:EmailAddress>ana@example.com</t:EmailAddress><t:RoutingType>SMTP</t:RoutingType></t:Mailbox></t:ToRecipients><t:From><t:Mailbox>{from}</t:Mailbox></t:From></t:Message></m:Items></m:GetItemResponseMessage></m:ResponseMessages></m:GetItemResponse></s:Body></s:Envelope>"#
    )
}

#[test]
fn a_messages_origin_has_its_sender_recipients_and_the_servers_check() {
    let from = "<t:EmailAddress>bia@example.com</t:EmailAddress><t:RoutingType>SMTP</t:RoutingType>";
    let client = Client::with_transport(move |_: &str| Ok(origin_reply(from)));

    let origin = client.origin("AAMk-one").unwrap();

    assert_eq!(
        (origin.from.as_str(), origin.to.as_str()),
        ("bia@example.com", "ana@example.com")
    );
    assert_eq!(origin.authentication.spf.as_deref(), Some("pass"));
}

#[test]
fn a_sender_of_the_organization_is_named_by_the_smtp_address() {
    let from = "<t:EmailAddress>/O=EX/CN=DANI</t:EmailAddress><t:RoutingType>EX</t:RoutingType>";

    assert_eq!(
        open::parse_origin(&origin_reply(from)).unwrap().from,
        "dani@example.com"
    );
}
