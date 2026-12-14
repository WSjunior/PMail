//! The folders a sync keeps: every mail folder with its parent, counts and the job Exchange gives it.

use pmail_core::sync::{RemoteFolder, Role};
use pmail_ews::client::Client;
use pmail_ews::{Error, soap};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// A server whose distinguished `archive` answers `archive`.
fn client(archive: &'static str) -> Client {
    Client::with_transport(move |soap: &str| {
        if soap.contains("<m:FindFolder") {
            Ok(fixture("folder-tree.xml"))
        } else if soap.contains(r#"<t:DistinguishedFolderId Id="archive"/>"#) {
            Ok(fixture(archive))
        } else if soap.contains(r#"<t:DistinguishedFolderId Id="inbox"/>"#) {
            Ok(fixture("well-known.xml"))
        } else {
            Err(Error::Http(format!("unexpected request: {soap}")))
        }
    })
}

fn by_id(folders: &[RemoteFolder], id: &str) -> RemoteFolder {
    folders
        .iter()
        .find(|f| f.id == id)
        .unwrap_or_else(|| panic!("{id} missing"))
        .clone()
}

#[test]
fn the_folder_tree_asks_for_each_folder_total() {
    assert!(soap::folders().contains(r#"<t:FieldURI FieldURI="folder:TotalCount"/>"#));
    let all = soap::parse_folders(&fixture("folder-tree.xml")).unwrap();
    let inbox = all.iter().find(|f| f.id == "F-inbox").unwrap();
    assert_eq!((inbox.unread, inbox.total), (3, 120));
}

#[test]
fn the_known_folders_reply_keeps_a_place_for_each_folder_asked() {
    let found = soap::parse_known_each(&fixture("well-known.xml")).unwrap();
    assert_eq!(found[3].as_deref(), Some("F-trash"));
    assert_eq!(found[4], None);
    assert_eq!(found.len(), 6);
}

#[test]
fn each_mail_folder_comes_with_its_parent_name_and_counts() {
    let folders = client("archive.xml").remote_folders().unwrap();
    assert_eq!(
        by_id(&folders, "F-sub"),
        RemoteFolder {
            id: "F-sub".into(),
            parent: Some("F-inbox".into()),
            name: "Notas fiscais".into(),
            role: None,
            unread: 0,
            total: 7,
        }
    );
    let inbox = by_id(&folders, "F-inbox");
    assert_eq!((inbox.parent, inbox.unread, inbox.total), (None, 3, 120));
    assert_eq!(by_id(&folders, "F-projetos").name, "Projetos");
}

#[test]
fn the_folders_exchange_names_get_their_roles() {
    let folders = client("archive.xml").remote_folders().unwrap();
    let roles: Vec<(&str, Option<Role>)> = [
        "F-inbox",
        "F-sent",
        "F-drafts",
        "F-trash",
        "F-junk",
        "F-morto",
        "F-archive",
    ]
    .into_iter()
    .map(|id| (id, by_id(&folders, id).role))
    .collect();
    assert_eq!(
        roles,
        [
            ("F-inbox", Some(Role::Inbox)),
            ("F-sent", Some(Role::Sent)),
            ("F-drafts", Some(Role::Drafts)),
            ("F-trash", Some(Role::Trash)),
            // The junk folder was not found by its name: no role, still listed.
            ("F-junk", None),
            ("F-morto", Some(Role::Archive)),
            ("F-archive", None),
        ]
    );
}

#[test]
fn without_a_distinguished_archive_the_top_archive_folder_is_the_archive() {
    for archive in ["archive-missing.xml", "fault.xml"] {
        let folders = client(archive).remote_folders().unwrap();
        assert_eq!(by_id(&folders, "F-archive").role, Some(Role::Archive), "{archive}");
        assert_eq!(by_id(&folders, "F-morto").role, None, "{archive}");
    }
}

#[test]
fn the_outbox_other_kinds_of_folder_and_what_lies_in_deleted_items_are_left_out() {
    let folders = client("archive.xml").remote_folders().unwrap();
    for id in ["F-outbox", "F-cal", "F-contacts", "F-old"] {
        assert!(folders.iter().all(|f| f.id != id), "{id}");
    }
    assert_eq!(folders.len(), 9);
}

#[test]
fn the_named_folders_are_asked_for_once() {
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = asked.clone();
    let client = Client::with_transport(move |soap: &str| {
        let find = soap.contains("<m:FindFolder");
        log.lock().unwrap().push(find);
        if find {
            Ok(fixture("folder-tree.xml"))
        } else if soap.contains(r#"<t:DistinguishedFolderId Id="archive"/>"#) {
            Ok(fixture("archive.xml"))
        } else {
            Ok(fixture("well-known.xml"))
        }
    });

    let first = client.remote_folders().unwrap();
    asked.lock().unwrap().clear();
    let again = client.remote_folders().unwrap();

    assert_eq!((again, asked.lock().unwrap().clone()), (first, vec![true]));
}

#[test]
fn named_folders_that_failed_are_asked_for_again() {
    let failing = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let fail = failing.clone();
    let client = Client::with_transport(move |soap: &str| {
        if soap.contains("<m:FindFolder") {
            Ok(fixture("folder-tree.xml"))
        } else if fail.load(std::sync::atomic::Ordering::SeqCst) {
            Err(Error::Http("sem rede".into()))
        } else if soap.contains(r#"<t:DistinguishedFolderId Id="archive"/>"#) {
            Ok(fixture("archive.xml"))
        } else {
            Ok(fixture("well-known.xml"))
        }
    });
    assert!(client.remote_folders().is_err());
    failing.store(false, std::sync::atomic::Ordering::SeqCst);

    let folders = client.remote_folders().unwrap();

    assert_eq!(by_id(&folders, "F-inbox").role, Some(Role::Inbox));
}
