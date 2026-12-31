//! A folder's messages synced as Thunderbird syncs them: `SyncFolderItems` with the headers in its item shape, so
//! one call per batch of changes brings what the list shows.

use std::sync::Mutex;

use pmail_core::sync::{Batch, Change, Header};
use pmail_ews::Error;
use pmail_ews::client::Client;
use pmail_ews::soap::Place;
use pmail_ews::sync;

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn the_first_sync_asks_for_256_changes_with_the_headers_and_no_state() {
    let xml = sync::sync_items(&Place::Id("F-inbox"), None);
    assert!(xml.contains(r#"<m:SyncFolderId><t:FolderId Id="F-inbox"/></m:SyncFolderId>"#));
    assert!(xml.contains("<m:MaxChangesReturned>256</m:MaxChangesReturned>"));
    assert!(xml.contains("<t:BaseShape>IdOnly</t:BaseShape>"));
    assert!(!xml.contains("<m:SyncState>"));
    for field in [
        "item:Subject",
        "message:From",
        "message:Sender",
        "item:DateTimeReceived",
        "message:IsRead",
        "item:HasAttachments",
        "item:Size",
        "message:InternetMessageId",
        "item:Flag",
        "item:Preview",
    ] {
        assert!(xml.contains(&format!(r#"<t:FieldURI FieldURI="{field}"/>"#)), "{field}");
    }
}

#[test]
fn a_later_sync_resumes_from_the_state_it_is_given() {
    let xml = sync::sync_items(&Place::Id("F-inbox"), Some("H4sI<&>"));
    assert!(xml.contains("<m:SyncState>H4sI&lt;&amp;&gt;</m:SyncState><m:MaxChangesReturned>"));
}

#[test]
fn creates_and_updates_are_upserts_read_changes_are_flags_and_deletes_are_removals() {
    let batch = sync::parse_sync_items(&fixture("sync-items.xml")).unwrap();
    let kinds: Vec<String> = batch
        .changes
        .iter()
        .map(|c| match c {
            Change::Upsert(h) => format!("upsert {}", h.id),
            Change::Flags { id, unread, flagged } => format!("flags {id} {unread} {flagged:?}"),
            Change::Remove(id) => format!("remove {id}"),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "upsert AAMk-one",
            "upsert AAMk-two",
            "upsert AAMk-three",
            "flags AAMk-four true None",
            "remove AAMk-five",
        ]
    );
}

#[test]
fn a_created_message_carries_the_headers_the_list_shows() {
    let batch = sync::parse_sync_items(&fixture("sync-items.xml")).unwrap();
    let Change::Upsert(header) = &batch.changes[0] else {
        panic!("not an upsert");
    };
    assert_eq!(
        *header,
        Header {
            id: "AAMk-one".into(),
            message_id: "abc.123@example.com".into(),
            from_name: "Ana Souza".into(),
            from_address: "ana@example.com".into(),
            subject: "Proposta & contrato".into(),
            preview: "Segue a proposta revisada.".into(),
            received: 1_797_178_894,
            unread: true,
            flagged: true,
            has_attachment: true,
            size: 25_444,
            ..Header::default()
        }
    );
}

#[test]
fn an_exchange_internal_sender_keeps_the_name_without_an_address() {
    let batch = sync::parse_sync_items(&fixture("sync-items.xml")).unwrap();
    let Change::Upsert(header) = &batch.changes[1] else {
        panic!("not an upsert");
    };
    assert_eq!(
        (header.from_name.as_str(), header.from_address.as_str()),
        ("Bruno Lima", "")
    );
    assert!(!header.unread && !header.flagged);
}

#[test]
fn a_message_without_from_is_from_its_sender() {
    let batch = sync::parse_sync_items(&fixture("sync-items.xml")).unwrap();
    let Change::Upsert(header) = &batch.changes[2] else {
        panic!("not an upsert");
    };
    assert_eq!(
        (header.from_name.as_str(), header.from_address.as_str()),
        ("Lista", "lista@example.com")
    );
}

#[test]
fn the_batch_ends_with_the_new_state_and_whether_more_changes_wait() {
    let batch = sync::parse_sync_items(&fixture("sync-items.xml")).unwrap();
    assert_eq!((batch.state.as_str(), batch.more), ("H4sIAAAA-next", true));
    let last = sync::parse_sync_items(&fixture("sync-done.xml")).unwrap();
    assert_eq!(
        last,
        Batch {
            changes: Vec::new(),
            state: "H4sIAAAA-last".into(),
            more: false,
        }
    );
}

#[test]
fn an_invalid_sync_state_is_its_own_error_so_the_sync_starts_over() {
    let error = sync::parse_sync_items(&fixture("sync-invalid-state.xml")).unwrap_err();
    assert!(matches!(error, Error::SyncState));
    assert_eq!(error.kind(), "sync-state");
}

#[test]
fn the_client_syncs_a_folder_by_its_id_in_one_call() {
    let calls = Mutex::new(0);
    let client = Client::with_transport(move |soap: &str| {
        *calls.lock().unwrap() += 1;
        assert_eq!(*calls.lock().unwrap(), 1, "one call");
        assert!(soap.contains(r#"<t:FolderId Id="F-inbox"/>"#));
        assert!(soap.contains("<m:SyncState>H4sIAAAA-prev</m:SyncState>"));
        Ok(fixture("sync-items.xml"))
    });
    let batch = client.sync_items("F-inbox", Some("H4sIAAAA-prev")).unwrap();
    assert_eq!(batch.changes.len(), 5);
}

#[test]
fn a_control_character_in_a_message_does_not_stop_its_folders_sync() {
    let reply = fixture("sync-items.xml").replacen("<t:Subject>", "<t:Subject>a&#x2;b&#3;c\u{1}&#xD;&amp;#x2;", 1);
    let client = Client::with_transport(move |_: &str| Ok(reply.clone()));

    let batch = client.sync_items("F-inbox", None).unwrap();

    let subject = batch.changes.iter().find_map(|c| match c {
        Change::Upsert(h) => Some(h.subject.as_str()),
        _ => None,
    });
    assert!(subject.unwrap().starts_with("a\u{fffd}b\u{fffd}c\u{fffd}\r&#x2;"));
}
