//! The numbers a contact has twice, and the cleaning that takes only them.

use std::sync::{Arc, Mutex};

use pmail_core::Phone;
use pmail_ews::Error;
use pmail_ews::client::Client;
use pmail_ews::phones::repeats;

const HEAD: &str = r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><m:R xmlns:m="http://schemas.microsoft.com/exchange/services/2006/messages" xmlns:t="http://schemas.microsoft.com/exchange/services/2006/types">"#;
const TAIL: &str = "</m:R></s:Body></s:Envelope>";

const FAX: &str = r#"<t:Entry Key="BusinessFax">6233330000</t:Entry>"#;
const WORK: &str = r#"<t:Entry Key="BusinessPhone">(62) 3333-0000</t:Entry>"#;
const HOME_2: &str = r#"<t:Entry Key="HomePhone2">62 99999-0000</t:Entry>"#;
const MOBILE: &str = r#"<t:Entry Key="MobilePhone">+55 62 99999-0000</t:Entry>"#;

/// Ana's contact with these numbers, at version `key`, with a photo of `photo` bytes.
fn ana(key: &str, phones: &str, photo: u32) -> String {
    format!(
        r#"{HEAD}<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Contact><t:ItemId Id="C-ana" ChangeKey="{key}"/><t:Size>{}</t:Size><t:LastModifiedTime>2026-12-29T00:00:0{}Z</t:LastModifiedTime><t:Attachments><t:FileAttachment><t:Name>ContactPicture.jpg</t:Name><t:Size>{photo}</t:Size></t:FileAttachment></t:Attachments><t:DisplayName>Ana Souza</t:DisplayName><t:PhoneNumbers>{phones}</t:PhoneNumbers></t:Contact></m:Items></m:GetItemResponseMessage>{TAIL}"#,
        phones.len(),
        key.len(),
    )
}

/// A server with Ana's contact, answering `update` to a change and `after` from then on; and the changes asked.
fn server(before: String, update: &'static str, after: String) -> (Client, Arc<Mutex<Vec<String>>>) {
    let changes = Arc::new(Mutex::new(Vec::new()));
    let asked = changes.clone();
    let client = Client::with_transport(move |soap: &str| {
        let mut asked = asked.lock().unwrap();
        if soap.contains("<m:SyncFolderItems>") {
            Ok(format!(
                r#"{HEAD}<m:SyncFolderItemsResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:SyncState>S</m:SyncState><m:IncludesLastItemInRange>true</m:IncludesLastItemInRange><m:Changes><t:Create><t:Contact><t:ItemId Id="C-ana"/></t:Contact></t:Create></m:Changes></m:SyncFolderItemsResponseMessage>{TAIL}"#
            ))
        } else if soap.contains("<m:UpdateItem ") {
            asked.push(soap.to_owned());
            Ok(format!("{HEAD}{update}{TAIL}"))
        } else if soap.contains("<m:GetItem>") {
            Ok(if asked.is_empty() {
                before.clone()
            } else {
                after.clone()
            })
        } else {
            Err(Error::Http(format!("unexpected request: {soap}")))
        }
    });
    (client, changes)
}

const DONE: &str = r#"<m:UpdateItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode></m:UpdateItemResponseMessage>"#;
const CONFLICT: &str = r#"<m:UpdateItemResponseMessage ResponseClass="Error"><m:MessageText>conflito</m:MessageText><m:ResponseCode>ErrorIrresolvableConflict</m:ResponseCode></m:UpdateItemResponseMessage>"#;

fn all() -> String {
    [FAX, WORK, HOME_2, MOBILE].concat()
}

#[test]
fn the_preview_names_what_stays_and_what_goes_and_changes_nothing() {
    let (client, changes) = server(ana("K1", &all(), 900), DONE, String::new());

    let contacts = client.contact_phones().unwrap();

    let [ana] = contacts.as_slice() else {
        panic!("one contact: {contacts:?}");
    };
    assert_eq!(
        (ana.name.as_str(), ana.phones.len(), ana.repeats.len()),
        ("Ana Souza", 4, 1)
    );
    assert_eq!(ana.repeats[0].kept.label, "MobilePhone");
    assert_eq!(ana.repeats[0].gone[0].number, "62 99999-0000");
    assert!(changes.lock().unwrap().is_empty());
}

#[test]
fn cleaning_deletes_only_the_repeated_entry_of_the_version_read() {
    let (client, changes) = server(
        ana("K1", &all(), 900),
        DONE,
        ana("K22", &[FAX, WORK, MOBILE].concat(), 900),
    );

    let gone = client.clean_phones("C-ana").unwrap();

    assert_eq!(gone[0].gone[0].label, "HomePhone2");
    let changes = changes.lock().unwrap();
    assert!(
        changes[0].contains(
            r#"<t:ItemId Id="C-ana" ChangeKey="K1"/><t:Updates><t:DeleteItemField><t:IndexedFieldURI FieldURI="contacts:PhoneNumber" FieldIndex="HomePhone2"/></t:DeleteItemField></t:Updates>"#
        ) && changes[0].contains(r#"ConflictResolution="NeverOverwrite""#),
        "{}",
        changes[0]
    );
}

#[test]
fn a_cleaning_that_touched_anything_else_is_an_error() {
    let clean = [FAX, WORK, MOBILE].concat();
    for (what, after) in [
        ("the photo", ana("K22", &clean, 0)),
        ("another number", ana("K22", &[FAX, MOBILE].concat(), 900)),
        ("nothing went", ana("K22", &all(), 900)),
    ] {
        let (client, _) = server(ana("K1", &all(), 900), DONE, after);
        assert!(client.clean_phones("C-ana").is_err(), "{what}");
    }
    let (client, _) = server(ana("K1", &all(), 900), CONFLICT, ana("K22", &clean, 900));
    assert!(client.clean_phones("C-ana").is_err(), "a contact changed meanwhile");
}

#[test]
fn a_contact_with_no_repeated_number_is_left_alone() {
    let (client, changes) = server(ana("K1", &[FAX, WORK].concat(), 900), DONE, String::new());

    assert!(client.clean_phones("C-ana").is_err());

    assert!(changes.lock().unwrap().is_empty());
}

#[test]
fn a_specific_label_stays_over_a_catch_all() {
    let phone = |label: &str| Phone {
        label: label.into(),
        number: "(62) 3333-0000".into(),
    };

    let found = repeats(&[phone("PrimaryPhone"), phone("OtherTelephone"), phone("HomePhone")]);

    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kept.label, "HomePhone");
    assert_eq!(found[0].gone.len(), 2);
}
