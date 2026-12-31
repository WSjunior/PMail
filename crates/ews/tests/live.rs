//! Read-only checks against a real account, in an account file (`EWS_URL`, `USERNAME`, `PASSWORD` or a
//! `SECRETS_COMMAND`) that `PMAIL_EWS_ENV` names: `PMAIL_EWS_ENV=<file> cargo nextest run -p pmail-ews --run-ignored
//! only live`. Without it each test says so and passes. Nothing here moves, flags, deletes or sends; only counts are
//! printed.

use std::collections::HashSet;
use std::time::Duration;

use pmail_core::ContactChange;
use pmail_core::sync::{Change, Role};
use pmail_ews::client::Client;
use pmail_ews::config;
use pmail_ews::transport::Session;
use pmail_ews::watch::Told;

/// The account in the file `PMAIL_EWS_ENV` names; none, said on stderr, when it names none.
fn account() -> Option<config::Account> {
    let Some(path) = std::env::var_os("PMAIL_EWS_ENV").filter(|p| !p.is_empty()) else {
        eprintln!("skipped: PMAIL_EWS_ENV names no account file");
        return None;
    };
    Some(config::read(std::path::Path::new(&path)).unwrap())
}

#[test]
#[ignore = "reaches the real server in the account file PMAIL_EWS_ENV names"]
fn live_sync_of_folders_inbox_and_contacts() {
    let Some(account) = account() else {
        return;
    };
    let client = Client::new(account);
    let folders = client.remote_folders().unwrap();
    let roles: Vec<Role> = folders.iter().filter_map(|f| f.role).collect();
    println!("folders: {}, roles: {roles:?}", folders.len());
    for role in [Role::Inbox, Role::Sent, Role::Trash] {
        assert!(roles.contains(&role), "{role:?}");
    }
    let inbox = folders.iter().find(|f| f.role == Some(Role::Inbox)).unwrap();

    let mut state: Option<String> = None;
    let mut ids = HashSet::new();
    let mut calls = 0;
    let mut first = None;
    loop {
        let batch = client.sync_items(&inbox.id, state.as_deref()).unwrap();
        calls += 1;
        for change in &batch.changes {
            if let Change::Upsert(header) = change {
                first.get_or_insert_with(|| header.clone());
                ids.insert(header.id.clone());
            }
        }
        state = Some(batch.state);
        if !batch.more {
            break;
        }
    }
    println!(
        "inbox: {} items in {calls} calls, folder total {}",
        ids.len(),
        inbox.total
    );
    assert_eq!(ids.len(), inbox.total as usize);
    let again = client.sync_items(&inbox.id, state.as_deref()).unwrap();
    println!("second sync: {} changes, more {}", again.changes.len(), again.more);
    assert!(again.changes.is_empty() && !again.more);

    let header = first.unwrap();
    let empty = |s: &str| s.is_empty();
    println!(
        "first header: subject {}, from {}, message-id {}, preview {}, received {}, size {}",
        !empty(&header.subject),
        !empty(&header.from_address),
        !empty(&header.message_id),
        !empty(&header.preview),
        header.received,
        header.size
    );
    let opened = client.open(&header.id).unwrap();
    println!(
        "opened: html {} bytes, to {}, cc {}, attachments {}",
        opened.html.len(),
        opened.to.split(", ").filter(|a| !a.is_empty()).count(),
        opened.cc.split(", ").filter(|a| !a.is_empty()).count(),
        opened.attachments.len()
    );
    assert_ne!(opened.html, "");

    let mut state: Option<String> = None;
    let (mut upserts, mut removes, mut with_email) = (0, 0, 0);
    loop {
        let batch = client.contacts(state.as_deref()).unwrap();
        for change in &batch.changes {
            match change {
                ContactChange::Upsert(c) => {
                    upserts += 1;
                    with_email += usize::from(!c.contact.emails.is_empty());
                }
                ContactChange::Remove(_) => removes += 1,
            }
        }
        state = Some(batch.state);
        if !batch.more {
            break;
        }
    }
    println!("contacts: {upserts} upserts ({with_email} with an address), {removes} removals");
    assert!(upserts > 0);
    let again = client.contacts(state.as_deref()).unwrap();
    assert_eq!(again.changes.len(), 0);
}

#[test]
#[ignore = "reaches the real server in the account file PMAIL_EWS_ENV names"]
fn live_autodiscover_post_signs_in() {
    let Some(account) = account() else {
        return;
    };
    let root = account.url.split("/EWS/").next().unwrap().to_owned();
    let address = std::env::var("PMAIL_LIVE_ADDRESS").unwrap();
    let request = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><Autodiscover xmlns="http://schemas.microsoft.com/exchange/autodiscover/outlook/requestschema/2006"><Request><EMailAddress>{address}</EMailAddress><AcceptableResponseSchema>http://schemas.microsoft.com/exchange/autodiscover/outlook/responseschema/2006a</AcceptableResponseSchema></Request></Autodiscover>"#
    );
    let session = Session::new(account);
    let (status, body) = session
        .post_to(&format!("{root}/autodiscover/autodiscover.xml"), &request, "text/xml")
        .unwrap();
    println!("autodiscover: HTTP {status}, EwsUrl {}", body.contains("<EwsUrl>"));
    assert_eq!(status, 200);
}

#[test]
#[ignore = "reaches the real server in the account file PMAIL_EWS_ENV names"]
fn live_folder_uses_and_contact_phones() {
    let Some(account) = account() else {
        return;
    };
    let client = Client::new(account);
    let uses = client.folder_uses().unwrap();
    let (free, kept): (Vec<_>, Vec<_>) = uses
        .iter()
        .filter(|f| f.messages == 0)
        .partition(|f| f.kept().is_none());
    println!(
        "folders: {}, empty that may go {}, empty that stay {}",
        uses.len(),
        free.len(),
        kept.len()
    );
    assert!(uses.iter().any(|f| f.system && !f.path.is_empty()));

    let contacts = client.contact_phones().unwrap();
    let numbers: usize = contacts.iter().map(|c| c.phones.len()).sum();
    let repeated = contacts.iter().filter(|c| !c.repeats.is_empty()).count();
    println!(
        "contacts: {}, numbers {numbers}, with a repeated one {repeated}",
        contacts.len()
    );
    assert_ne!(contacts.len(), 0);
}

/// The folder ids the push names are the ones the folder list gives: marks nothing, so it needs mail to arrive or
/// change within `PMAIL_LIVE_WATCH` minutes.
#[test]
#[ignore = "reaches the real server in the account file PMAIL_EWS_ENV names"]
fn live_push_names_the_folders_that_changed() {
    let Some(account) = account() else {
        return;
    };
    let minutes = std::env::var("PMAIL_LIVE_WATCH").map_or(1, |m| m.parse().unwrap());
    let client = Client::new(account);
    let folders: HashSet<String> = client.remote_folders().unwrap().into_iter().map(|f| f.id).collect();
    let (mut known, mut other, mut quiet) = (0, 0, 0);
    client
        .watch(Duration::from_mins(minutes), &mut |told| {
            match told {
                Told::Folders(ids) => {
                    for id in ids {
                        if folders.contains(&id) {
                            known += 1;
                        } else {
                            other += 1;
                        }
                    }
                }
                Told::Quiet => quiet += 1,
                Told::Restarted => {}
            }
            known == 0
        })
        .unwrap();
    println!("push: {known} known folders, {other} others, {quiet} signs of life");
    assert_ne!(known + quiet, 0);
}
