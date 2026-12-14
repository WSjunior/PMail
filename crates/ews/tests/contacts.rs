//! The Contacts folder synced as the address book keeps it: `SyncFolderItems` for what changed, then `GetItem` for
//! the changed contacts' fields.

use std::fmt::Write;
use std::sync::Mutex;

use pmail_core::{Contact, ContactChange, RemoteContact};
use pmail_ews::client::Client;
use pmail_ews::{Error, contacts};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn server() -> Client {
    Client::with_transport(|soap: &str| {
        if soap.contains("<m:SyncFolderItems>") {
            assert!(soap.contains(r#"<m:SyncFolderId><t:DistinguishedFolderId Id="contacts"/></m:SyncFolderId>"#));
            Ok(fixture("contacts-sync.xml"))
        } else if soap.contains("<m:GetItem>") {
            Ok(fixture("contacts-items.xml"))
        } else {
            Err(Error::Http("unexpected request".into()))
        }
    })
}

#[test]
fn the_contacts_sync_resumes_from_its_state() {
    let xml = contacts::sync_contacts(Some("C-prev"));
    assert!(xml.contains("<m:SyncState>C-prev</m:SyncState>"));
    assert!(xml.contains("<m:MaxChangesReturned>256</m:MaxChangesReturned>"));
}

#[test]
fn the_details_are_asked_with_every_property_and_a_text_body() {
    let xml = contacts::get_contacts(&["C-ana".into(), "C-bia".into()]);
    assert!(xml.contains("<t:BaseShape>AllProperties</t:BaseShape><t:BodyType>Text</t:BodyType>"));
    assert!(xml.contains(r#"<m:ItemIds><t:ItemId Id="C-ana"/><t:ItemId Id="C-bia"/></m:ItemIds>"#));
}

#[test]
fn a_contact_carries_the_fields_of_its_card() {
    let batch = server().contacts(None).unwrap();
    let ContactChange::Upsert(ana) = &batch.changes[0] else {
        panic!("not an upsert");
    };
    assert_eq!(
        *ana,
        RemoteContact {
            id: "C-ana".into(),
            etag: "CK-ana-2".into(),
            contact: Contact {
                uid: "C-ana".into(),
                name: "Ana Souza".into(),
                first: "Ana".into(),
                last: "Souza".into(),
                nickname: "Aninha".into(),
                emails: vec!["ana@example.com".into(), "ana.pessoal@example.com".into()],
                phones: vec!["+55 62 3333-0000".into(), "+55 62 99999-0000".into()],
                organization: "Clínica Exemplo".into(),
                title: "Diretora".into(),
                address: "Rua 1, 100, Goiânia, GO, 74000-000, Brasil".into(),
                birthday: "1990-08-29".into(),
                notes: "Cliente desde 2020.\nPrefere e-mail.".into(),
            },
        }
    );
}

#[test]
fn a_contact_without_a_display_name_is_named_by_first_and_last_and_lives_at_home() {
    let batch = server().contacts(None).unwrap();
    let ContactChange::Upsert(bia) = &batch.changes[1] else {
        panic!("not an upsert");
    };
    assert_eq!(
        (
            bia.contact.name.as_str(),
            bia.contact.address.as_str(),
            bia.contact.birthday.as_str()
        ),
        ("Bia Lima", "Rua das Flores, 5, Anápolis", "1985-02-10")
    );
}

#[test]
fn distribution_lists_and_contacts_gone_meanwhile_are_skipped_and_deletes_are_removals() {
    let batch = server().contacts(Some("C-prev")).unwrap();
    let ids: Vec<String> = batch
        .changes
        .iter()
        .map(|c| match c {
            ContactChange::Upsert(r) => format!("upsert {}", r.id),
            ContactChange::Remove(id) => format!("remove {id}"),
        })
        .collect();
    assert_eq!(ids, ["upsert C-ana", "upsert C-bia", "remove C-old"]);
    assert_eq!((batch.state.as_str(), batch.more), ("C-next", false));
}

#[test]
fn contact_details_are_fetched_fifty_at_a_time() {
    let creates = (0..120).fold(String::new(), |mut all, i| {
        let _ = write!(
            all,
            r#"<t:Create><t:Contact><t:ItemId Id="C-{i}" ChangeKey="K"/></t:Contact></t:Create>"#
        );
        all
    });
    let reply = fixture("contacts-sync.xml").replacen("<m:Changes>", &format!("<m:Changes>{creates}"), 1);
    let asked = std::sync::Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    let client = Client::with_transport(move |soap: &str| {
        if soap.contains("<m:SyncFolderItems>") {
            return Ok(reply.clone());
        }
        seen.lock().unwrap().push(soap.matches("<t:ItemId ").count());
        Ok(fixture("contacts-items.xml"))
    });
    client.contacts(None).unwrap();
    assert_eq!(*asked.lock().unwrap(), [50, 50, 23]);
}

#[test]
fn an_expired_contacts_state_is_the_sync_state_error() {
    let client = Client::with_transport(|_: &str| Ok(fixture("sync-invalid-state.xml")));
    assert!(matches!(client.contacts(Some("C-old")), Err(Error::SyncState)));
}
