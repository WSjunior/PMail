//! The store through its public API, on a database in memory or in a temporary folder.

use pmail_core::sync::{Batch, Change, Header, RemoteFolder, Role};
use pmail_core::{Conditions, Contact, ContactBatch, ContactChange, RemoteContact, Target, Terms};
use pmail_store::{BookKind, NewAccount, NewAlert, Opened, Outcome, Query, Restart, Server, Store, StoredAttachment};

fn store() -> Store {
    Store::in_memory().unwrap()
}

fn exchange(store: &Store) -> i64 {
    store
        .add_account(&NewAccount {
            name: "Trabalho".into(),
            full_name: "Ana Souza".into(),
            email: "ana@example.com".into(),
            server: Server::Exchange {
                url: "https://mail.example.com/EWS/Exchange.asmx".into(),
                username: "ana".into(),
            },
        })
        .unwrap()
}

fn remote(id: &str, parent: Option<&str>, role: Option<Role>) -> RemoteFolder {
    RemoteFolder {
        id: id.into(),
        parent: parent.map(Into::into),
        name: id.into(),
        role,
        unread: 0,
        total: 0,
    }
}

fn header(id: &str, received: i64) -> Header {
    Header {
        id: id.into(),
        subject: format!("Assunto {id}"),
        from_name: "Bia".into(),
        from_address: "bia@example.com".into(),
        received,
        unread: true,
        ..Header::default()
    }
}

fn inbox(store: &Store, account: i64) -> i64 {
    store
        .replace_folders(account, &[remote("in", None, Some(Role::Inbox))])
        .unwrap();
    store.folder_by_role(account, Role::Inbox).unwrap().unwrap().id
}

fn upserts(ids: &[(&str, i64)], state: &str) -> Batch {
    Batch {
        changes: ids.iter().map(|&(id, at)| Change::Upsert(header(id, at))).collect(),
        state: state.into(),
        more: false,
    }
}

#[test]
fn an_added_account_reads_back_with_its_server() {
    let store = store();
    let id = exchange(&store);

    let account = store.account(id).unwrap();

    assert_eq!(
        account.server,
        Server::Exchange {
            url: "https://mail.example.com/EWS/Exchange.asmx".into(),
            username: "ana".into()
        }
    );
}

#[test]
fn a_new_account_checks_mail_every_ten_minutes_as_thunderbird() {
    let store = store();
    let id = exchange(&store);

    assert_eq!(store.account(id).unwrap().check_minutes, 10);
}

#[test]
fn the_account_name_changes_alone() {
    let store = store();
    let id = exchange(&store);
    let mut account = store.account(id).unwrap();
    account.name = "Empresa".into();

    store.update_account(&account).unwrap();

    assert_eq!(store.account(id).unwrap().name, "Empresa");
}

#[test]
fn accounts_list_in_the_order_given() {
    let store = store();
    let first = exchange(&store);
    let second = exchange(&store);

    store.order_accounts(&[second, first]).unwrap();

    let ids: Vec<i64> = store.accounts().unwrap().iter().map(|a| a.id).collect();
    assert_eq!(ids, [second, first]);
}

#[test]
fn a_login_reads_back_as_written() {
    let store = store();
    store
        .set_login("ews://mail.example.com", "ews://mail.example.com", "ana", "s3nha")
        .unwrap();

    assert_eq!(
        store
            .login("ews://mail.example.com", "ews://mail.example.com", "ana")
            .unwrap()
            .as_deref(),
        Some("s3nha")
    );
}

#[test]
fn a_password_is_not_written_in_the_clear() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(folder.path()).unwrap();
    store
        .set_login("imap://h", "imap://h", "ana", "segredo-unico-123")
        .unwrap();
    drop(store);

    let bytes = std::fs::read(folder.path().join("pmail.db")).unwrap();
    let wal = std::fs::read(folder.path().join("pmail.db-wal")).unwrap_or_default();

    let needle = b"segredo-unico-123";
    assert!(
        ![bytes, wal]
            .iter()
            .any(|b| b.windows(needle.len()).any(|w| w == needle))
    );
}

#[test]
fn a_login_survives_reopening_the_profile() {
    let folder = tempfile::tempdir().unwrap();
    Store::open(folder.path())
        .unwrap()
        .set_login("imap://h", "imap://h", "ana", "abc")
        .unwrap();

    let reopened = Store::open(folder.path()).unwrap();

    assert_eq!(
        reopened.login("imap://h", "imap://h", "ana").unwrap().as_deref(),
        Some("abc")
    );
}

#[test]
fn folders_keep_their_parents() {
    let store = store();
    let account = exchange(&store);
    store
        .replace_folders(account, &[remote("a", None, None), remote("b", Some("a"), None)])
        .unwrap();

    let folders = store.folders(Some(account)).unwrap();
    let child = folders.iter().find(|f| f.remote_id == "b").unwrap();

    assert_eq!((child.depth, child.parent_id), (1, Some(folders[0].id)));
}

#[test]
fn a_folder_gone_from_the_server_leaves_with_its_messages() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store.apply(folder, &upserts(&[("m1", 10)], "s1")).unwrap();

    store.replace_folders(account, &[]).unwrap();

    assert_eq!(store.list(&Query::Role(Role::Inbox), false, 10).unwrap().0.len(), 0);
}

#[test]
fn a_batch_keeps_its_sync_state() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);

    store.apply(folder, &upserts(&[("m1", 10)], "estado-1")).unwrap();

    assert_eq!(store.folder(folder).unwrap().sync_state.as_deref(), Some("estado-1"));
}

#[test]
fn the_list_shows_the_newest_first() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store.apply(folder, &upserts(&[("old", 10), ("new", 20)], "s")).unwrap();

    let (rows, _) = store.list(&Query::Folder(folder), false, 10).unwrap();

    assert_eq!(rows[0].remote_id, "new");
}

#[test]
fn a_full_page_says_more_are_kept() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store
        .apply(folder, &upserts(&[("a", 1), ("b", 2), ("c", 3)], "s"))
        .unwrap();

    assert!(store.list(&Query::Folder(folder), false, 2).unwrap().1);
}

#[test]
fn the_unified_inbox_merges_every_account() {
    let store = store();
    let first = exchange(&store);
    let second = exchange(&store);
    let a = inbox(&store, first);
    let b = inbox(&store, second);
    store.apply(a, &upserts(&[("x", 10)], "s")).unwrap();
    store.apply(b, &upserts(&[("y", 20)], "s")).unwrap();

    let (rows, _) = store.list(&Query::Role(Role::Inbox), false, 10).unwrap();

    assert_eq!(
        rows.iter().map(|r| r.remote_id.as_str()).collect::<Vec<_>>(),
        ["y", "x"]
    );
}

#[test]
fn a_flag_change_marks_the_message_read() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store.apply(folder, &upserts(&[("m1", 10)], "s1")).unwrap();

    store
        .apply(
            folder,
            &Batch {
                changes: vec![Change::Flags {
                    id: "m1".into(),
                    unread: false,
                    flagged: None,
                }],
                state: "s2".into(),
                more: false,
            },
        )
        .unwrap();

    assert!(!store.list(&Query::Folder(folder), false, 10).unwrap().0[0].unread);
}

#[test]
fn a_removal_takes_the_message_out() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store.apply(folder, &upserts(&[("m1", 10)], "s1")).unwrap();

    store
        .apply(
            folder,
            &Batch {
                changes: vec![Change::Remove("m1".into())],
                state: "s2".into(),
                more: false,
            },
        )
        .unwrap();

    assert_eq!(store.list(&Query::Folder(folder), false, 10).unwrap().0.len(), 0);
}

#[test]
fn headers_without_recipients_keep_those_the_body_gave() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store.apply(folder, &upserts(&[("m1", 10)], "s1")).unwrap();
    let id = store.list(&Query::Folder(folder), false, 1).unwrap().0[0].id;
    store
        .put_body(
            id,
            &Opened {
                html: "<p>oi</p>".into(),
                to: "ana@example.com".into(),
                ..Opened::default()
            },
        )
        .unwrap();

    store.apply(folder, &upserts(&[("m1", 10)], "s2")).unwrap();

    assert_eq!(store.message(id).unwrap().to, "ana@example.com");
}

/// The folder's messages as kept: each one's remote id, row id and whether its body is kept, newest first.
fn kept(store: &Store, folder: i64) -> Vec<(String, i64, bool)> {
    store
        .list(&Query::Folder(folder), false, 100)
        .unwrap()
        .0
        .into_iter()
        .map(|m| (m.remote_id, m.id, store.body(m.id).unwrap().is_some()))
        .collect()
}

/// An inbox with `m1` (its body kept) and `m2`, synced to `s1`; the inbox and `m1`'s row id.
fn two_kept(store: &Store) -> (i64, i64) {
    let account = exchange(store);
    let folder = inbox(store, account);
    store.apply(folder, &upserts(&[("m1", 10), ("m2", 20)], "s1")).unwrap();
    let m1 = kept(store, folder)[1].1;
    store
        .put_body(
            m1,
            &Opened {
                html: "<p>oi</p>".into(),
                ..Opened::default()
            },
        )
        .unwrap();
    (folder, m1)
}

#[test]
fn a_sync_started_over_with_the_same_ids_keeps_what_it_did_not_list_yet() {
    let store = store();
    let (folder, m1) = two_kept(&store);
    let mut first = upserts(&[("m1", 10)], "f1");
    first.more = true;

    store.apply_restarted(folder, &first, Restart::SameIds).unwrap();

    assert_eq!(
        kept(&store, folder),
        [(String::from("m2"), m1 + 1, false), (String::from("m1"), m1, true)]
    );
}

#[test]
fn a_sync_started_over_with_the_same_ids_drops_what_did_not_come_back_once_complete() {
    let store = store();
    let (folder, m1) = two_kept(&store);
    let mut first = upserts(&[("m1", 10)], "f1");
    first.more = true;
    store.apply_restarted(folder, &first, Restart::SameIds).unwrap();

    store.apply(folder, &upserts(&[("m3", 30)], "f2")).unwrap();

    let remote_ids: Vec<(String, bool)> = kept(&store, folder).into_iter().map(|(r, _, body)| (r, body)).collect();
    assert_eq!(
        (remote_ids, kept(&store, folder).last().map(|m| m.1)),
        (vec![("m3".into(), false), ("m1".into(), true)], Some(m1))
    );
}

#[test]
fn a_sync_started_over_with_new_ids_drops_the_old_messages_with_its_first_batch() {
    let store = store();
    let (folder, _) = two_kept(&store);
    let mut first = upserts(&[("m1", 10)], "f1");
    first.more = true;

    store.apply_restarted(folder, &first, Restart::NewIds).unwrap();

    let remote_ids: Vec<(String, bool)> = kept(&store, folder).into_iter().map(|(r, _, body)| (r, body)).collect();
    assert_eq!(remote_ids, [("m1".into(), false)]);
}

#[test]
fn a_kept_body_reads_back_with_its_attachments() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store.apply(folder, &upserts(&[("m1", 10)], "s1")).unwrap();
    let id = store.list(&Query::Folder(folder), false, 1).unwrap().0[0].id;
    let attachment = StoredAttachment {
        id: "a1".into(),
        name: "nota.pdf".into(),
        size: "12 KB".into(),
    };
    store
        .put_body(
            id,
            &Opened {
                html: "<p>oi</p>".into(),
                attachments: vec![attachment.clone()],
                ..Opened::default()
            },
        )
        .unwrap();

    assert_eq!(store.body(id).unwrap().unwrap().attachments, [attachment]);
}

#[test]
fn the_messages_without_a_body_come_newest_first() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store.apply(folder, &upserts(&[("old", 1), ("new", 2)], "s")).unwrap();

    let missing = store.missing_bodies(folder, 1).unwrap();

    assert_eq!(missing[0].remote_id, "new");
}

#[test]
fn a_moved_message_keeps_its_body() {
    let store = store();
    let account = exchange(&store);
    store
        .replace_folders(
            account,
            &[
                remote("in", None, Some(Role::Inbox)),
                remote("arq", None, Some(Role::Archive)),
            ],
        )
        .unwrap();
    let inbox = store.folder_by_role(account, Role::Inbox).unwrap().unwrap().id;
    let archive = store.folder_by_role(account, Role::Archive).unwrap().unwrap().id;
    store.apply(inbox, &upserts(&[("m1", 10)], "s")).unwrap();
    let id = store.list(&Query::Folder(inbox), false, 1).unwrap().0[0].id;
    store
        .put_body(
            id,
            &Opened {
                html: "<p>corpo</p>".into(),
                ..Opened::default()
            },
        )
        .unwrap();

    let moved = store.move_message(id, archive, "m1-novo").unwrap();

    assert_eq!(store.body(moved).unwrap().unwrap().html, "<p>corpo</p>");
}

#[test]
fn search_finds_a_word_of_the_body() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store.apply(folder, &upserts(&[("m1", 10)], "s")).unwrap();
    let id = store.list(&Query::Folder(folder), false, 1).unwrap().0[0].id;
    store
        .put_body(
            id,
            &Opened {
                html: "<p>orçamento</p>".into(),
                text: "Segue o orçamento aprovado".into(),
                ..Opened::default()
            },
        )
        .unwrap();

    assert_eq!(store.search("orcam", 10).unwrap()[0].id, id);
}

#[test]
fn search_finds_the_sender() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store.apply(folder, &upserts(&[("m1", 10)], "s")).unwrap();

    assert_eq!(store.search("bia", 10).unwrap().len(), 1);
}

#[test]
fn removing_an_account_removes_its_mail() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store.apply(folder, &upserts(&[("m1", 10)], "s")).unwrap();

    store.remove_account(account).unwrap();

    assert_eq!(store.list(&Query::Role(Role::Inbox), false, 10).unwrap().0.len(), 0);
}

#[test]
fn a_profile_has_the_two_local_books() {
    let kinds: Vec<BookKind> = store().books().unwrap().iter().map(|b| b.kind).collect();

    assert_eq!(kinds, [BookKind::Personal, BookKind::Collected]);
}

fn personal(store: &Store) -> i64 {
    store.books().unwrap()[0].id
}

fn ana() -> Contact {
    Contact {
        name: "Ana Souza".into(),
        first: "Ana".into(),
        last: "Souza".into(),
        emails: vec!["ana@example.com".into(), "ana.souza@example.org".into()],
        ..Contact::default()
    }
}

#[test]
fn a_saved_contact_reads_back_with_its_addresses() {
    let store = store();
    let id = store.save_contact(personal(&store), None, &ana()).unwrap();

    assert_eq!(store.contact(id).unwrap().contact.emails, ana().emails);
}

#[test]
fn a_contact_made_here_gets_a_uid() {
    let store = store();
    let id = store.save_contact(personal(&store), None, &ana()).unwrap();

    assert_eq!(store.contact(id).unwrap().contact.uid.len(), 36);
}

#[test]
fn the_book_filter_matches_an_address() {
    let store = store();
    store.save_contact(personal(&store), None, &ana()).unwrap();

    assert_eq!(store.contacts(None, "souza@example.org").unwrap().len(), 1);
}

#[test]
fn completion_offers_the_primary_address_of_a_name_that_starts_with_what_was_typed() {
    let store = store();
    store
        .save_contact(
            personal(&store),
            None,
            &Contact {
                name: "Bruno Lima".into(),
                emails: vec!["b1@example.com".into(), "b2@example.com".into()],
                ..Contact::default()
            },
        )
        .unwrap();

    assert_eq!(
        store.complete("lim", 5).unwrap()[0].line(),
        "Bruno Lima <b1@example.com>"
    );
}

#[test]
fn completion_prefers_the_address_that_holds_what_was_typed() {
    let store = store();
    store.save_contact(personal(&store), None, &ana()).unwrap();

    assert_eq!(store.complete("souza", 5).unwrap()[0].email, "ana.souza@example.org");
}

#[test]
fn completion_puts_the_more_written_to_first() {
    let store = store();
    let book = personal(&store);
    store.save_contact(book, None, &ana()).unwrap();
    store
        .save_contact(
            book,
            None,
            &Contact {
                name: "Ana Lima".into(),
                emails: vec!["lima@example.com".into()],
                ..Contact::default()
            },
        )
        .unwrap();
    store.collect("Ana Lima", "lima@example.com").unwrap();

    assert_eq!(store.complete("ana", 5).unwrap()[0].email, "lima@example.com");
}

#[test]
fn sending_to_a_new_address_collects_it() {
    let store = store();
    store.collect("Carlos Dias", "carlos@example.com").unwrap();

    let collected = store.books().unwrap()[1].id;
    let found = store.contacts(Some(collected), "").unwrap();
    assert_eq!(
        (found[0].contact.first.as_str(), found[0].contact.last.as_str()),
        ("Carlos", "Dias")
    );
}

#[test]
fn sending_to_a_known_address_collects_nothing_new() {
    let store = store();
    store.save_contact(personal(&store), None, &ana()).unwrap();

    store.collect("Ana", "ana@example.com").unwrap();

    assert_eq!(store.contacts(None, "").unwrap().len(), 1);
}

fn carddav(store: &Store) -> i64 {
    let account = exchange(store);
    store
        .ensure_book(account, BookKind::CardDav, "Google", "https://example.com/book/")
        .unwrap()
}

fn from_server(id: &str, name: &str) -> ContactChange {
    ContactChange::Upsert(RemoteContact {
        id: id.into(),
        etag: "e1".into(),
        contact: Contact {
            uid: format!("uid-{id}"),
            name: name.into(),
            emails: vec![format!("{id}@example.com")],
            ..Contact::default()
        },
    })
}

#[test]
fn a_server_book_applies_its_changes_and_state() {
    let store = store();
    let book = carddav(&store);

    store
        .apply_contacts(
            book,
            &ContactBatch {
                changes: vec![from_server("c1", "Ana")],
                state: "token-1".into(),
                more: false,
            },
        )
        .unwrap();

    assert_eq!(
        (
            store.contacts(Some(book), "").unwrap().len(),
            store.book(book).unwrap().sync_state.as_deref()
        ),
        (1, Some("token-1"))
    );
}

#[test]
fn a_local_edit_waits_to_be_pushed() {
    let store = store();
    let book = carddav(&store);
    store
        .apply_contacts(
            book,
            &ContactBatch {
                changes: vec![from_server("c1", "Ana")],
                state: "t".into(),
                more: false,
            },
        )
        .unwrap();
    let id = store.contacts(Some(book), "").unwrap()[0].id;
    let mut edited = store.contact(id).unwrap().contact;
    edited.name = "Ana Maria".into();

    store.save_contact(book, Some(id), &edited).unwrap();

    assert_eq!(store.pending_contacts(book).unwrap().0[0].contact.name, "Ana Maria");
}

#[test]
fn a_server_change_does_not_overwrite_a_local_edit_not_yet_pushed() {
    let store = store();
    let book = carddav(&store);
    let batch = |name: &str| ContactBatch {
        changes: vec![from_server("c1", name)],
        state: "t".into(),
        more: false,
    };
    store.apply_contacts(book, &batch("Ana")).unwrap();
    let id = store.contacts(Some(book), "").unwrap()[0].id;
    let mut edited = store.contact(id).unwrap().contact;
    edited.name = "Ana Maria".into();
    store.save_contact(book, Some(id), &edited).unwrap();

    store.apply_contacts(book, &batch("Ana Servidor")).unwrap();

    assert_eq!(store.contact(id).unwrap().contact.name, "Ana Maria");
}

#[test]
fn an_edit_made_while_the_contact_was_being_pushed_waits_for_the_next_push() {
    let store = store();
    let book = carddav(&store);
    store
        .apply_contacts(
            book,
            &ContactBatch {
                changes: vec![from_server("c1", "Ana")],
                state: "t".into(),
                more: false,
            },
        )
        .unwrap();
    let id = store.contacts(Some(book), "").unwrap()[0].id;
    let mut edited = store.contact(id).unwrap().contact;
    edited.name = "Ana Maria".into();
    store.save_contact(book, Some(id), &edited).unwrap();
    let pushing = store.pending_contacts(book).unwrap().0.remove(0);
    edited.name = "Ana Maria Souza".into();
    store.save_contact(book, Some(id), &edited).unwrap();

    store.contact_pushed(pushing.id, pushing.revision, "c1", "e2").unwrap();

    let pending: Vec<(String, String)> = store
        .pending_contacts(book)
        .unwrap()
        .0
        .into_iter()
        .map(|c| (c.contact.name, c.etag))
        .collect();
    assert_eq!(pending, [("Ana Maria Souza".to_owned(), "e2".to_owned())]);
}

#[test]
fn a_contact_changed_while_its_deletion_was_being_pushed_is_kept() {
    let store = store();
    let book = carddav(&store);
    store
        .apply_contacts(
            book,
            &ContactBatch {
                changes: vec![from_server("c1", "Ana")],
                state: "t".into(),
                more: false,
            },
        )
        .unwrap();
    let id = store.contacts(Some(book), "").unwrap()[0].id;
    store.delete_contact(id).unwrap();
    let deleting = store.pending_contacts(book).unwrap().1.remove(0);
    store.delete_contact(id).unwrap();

    store.contact_purged(deleting.id, deleting.revision).unwrap();

    assert!(store.contact(id).is_ok());
}

#[test]
fn deleting_a_server_contact_hides_it_until_pushed() {
    let store = store();
    let book = carddav(&store);
    store
        .apply_contacts(
            book,
            &ContactBatch {
                changes: vec![from_server("c1", "Ana")],
                state: "t".into(),
                more: false,
            },
        )
        .unwrap();
    let id = store.contacts(Some(book), "").unwrap()[0].id;

    store.delete_contact(id).unwrap();

    assert_eq!(
        (
            store.contacts(Some(book), "").unwrap().len(),
            store.pending_contacts(book).unwrap().1.len()
        ),
        (0, 1)
    );
}

#[test]
fn an_exchange_book_refuses_edits() {
    let store = store();
    let account = exchange(&store);
    let book = store
        .ensure_book(account, BookKind::Exchange, "Contatos", "contacts")
        .unwrap();

    assert!(store.save_contact(book, None, &ana()).is_err());
}

#[test]
fn a_global_setting_reads_back() {
    let store = store();
    store.set_pref("autoRead", "true").unwrap();

    assert_eq!(store.pref("autoRead").unwrap().as_deref(), Some("true"));
}

#[test]
fn every_write_moves_the_version() {
    let store = store();
    let before = store.version();

    exchange(&store);

    assert!(store.version() > before);
}

#[test]
fn the_same_folders_again_leave_the_version_alone() {
    let store = store();
    let account = exchange(&store);
    let folders = [remote("a", None, Some(Role::Inbox)), remote("b", Some("a"), None)];
    store.replace_folders(account, &folders).unwrap();
    let before = store.version();

    store.replace_folders(account, &folders).unwrap();

    assert_eq!(store.version(), before);
}

#[test]
fn a_recounted_folder_moves_the_version() {
    let store = store();
    let account = exchange(&store);
    store.replace_folders(account, &[remote("a", None, None)]).unwrap();
    let before = store.version();

    store
        .replace_folders(
            account,
            &[RemoteFolder {
                unread: 3,
                ..remote("a", None, None)
            }],
        )
        .unwrap();

    assert!(store.version() > before);
}

#[test]
fn each_server_names_the_logins_it_signs_in_with() {
    use pmail_store::{Endpoint, Security};

    let end = |host: &str, username: &str| Endpoint {
        host: host.into(),
        port: 993,
        security: Security::Tls,
        username: username.into(),
        oauth: false,
    };
    let exchange = Server::Exchange {
        url: "https://Mail.Example.com:443/EWS/Exchange.asmx".into(),
        username: "CORP\\ana".into(),
    };
    let imap = Server::Imap {
        incoming: end("imap.example.com", "ana"),
        outgoing: end("SMTP.example.com", "ana@example.com"),
    };
    let pair = |origin: &str, username: &str| (origin.to_owned(), username.to_owned());

    assert_eq!(
        (
            exchange.logins("ana@example.com"),
            imap.logins("ana@example.com"),
            Server::Google.logins("ana@gmail.com"),
        ),
        (
            vec![pair("ews://mail.example.com", "CORP\\ana")],
            vec![
                pair("imap://imap.example.com", "ana"),
                pair("smtp://smtp.example.com", "ana@example.com")
            ],
            vec![pair(pmail_store::logins::GOOGLE_ORIGIN, "ana@gmail.com")],
        )
    );
}

#[test]
fn the_host_of_an_ews_address_is_its_origin() {
    use pmail_store::logins::{host, origin};

    assert_eq!(
        origin("ews", host("https://Mail.Example.com/EWS/Exchange.asmx")),
        "ews://mail.example.com"
    );
}

#[test]
fn a_port_is_not_part_of_the_host() {
    assert_eq!(
        pmail_store::logins::host("https://mail.example.com:8443/EWS/Exchange.asmx"),
        "mail.example.com"
    );
}

#[test]
fn a_password_reads_back_under_its_origin() {
    let store = Store::in_memory().unwrap();

    store.set_password("imap://imap.example.com", "ana", "segredo").unwrap();

    assert_eq!(
        store.password("imap://imap.example.com", "ana").unwrap().as_deref(),
        Some("segredo")
    );
}

fn arrived_ids(store: &Store) -> Vec<String> {
    store.take_arrived().unwrap().into_iter().map(|r| r.remote_id).collect()
}

#[test]
fn mail_a_later_sync_brings_into_an_inbox_has_arrived() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store.apply(folder, &upserts(&[("old", 10)], "s1")).unwrap();
    store.apply(folder, &upserts(&[("new", 20)], "s2")).unwrap();

    assert_eq!(arrived_ids(&store), ["new"]);
}

#[test]
fn arrived_mail_is_taken_once() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store.apply(folder, &upserts(&[("old", 10)], "s1")).unwrap();
    store.apply(folder, &upserts(&[("new", 20)], "s2")).unwrap();
    store.take_arrived().unwrap();

    assert_eq!(arrived_ids(&store), Vec::<String>::new());
}

#[test]
fn a_folders_first_sync_is_not_news_however_many_batches_it_takes() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    let mut first = upserts(&[("a", 10)], "s1");
    first.more = true;
    store.apply(folder, &first).unwrap();
    store.apply(folder, &upserts(&[("b", 5)], "s2")).unwrap();

    assert_eq!(arrived_ids(&store), Vec::<String>::new());
}

#[test]
fn a_sync_started_over_is_not_news() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store.apply(folder, &upserts(&[("a", 10)], "s1")).unwrap();
    store
        .apply_restarted(folder, &upserts(&[("x", 30)], "r1"), Restart::NewIds)
        .unwrap();

    assert_eq!(arrived_ids(&store), Vec::<String>::new());
}

#[test]
fn older_mail_fetched_below_the_kept_is_not_news() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store.apply(folder, &upserts(&[("a", 10)], "s1")).unwrap();
    store
        .apply_from(folder, &upserts(&[("older", 5)], "s1"), Some("s1"))
        .unwrap();

    assert_eq!(arrived_ids(&store), Vec::<String>::new());
}

#[test]
fn only_unread_inbox_mail_has_arrived() {
    let store = store();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store
        .replace_folders(
            account,
            &[remote("in", None, Some(Role::Inbox)), remote("other", None, None)],
        )
        .unwrap();
    let other = store
        .folders(Some(account))
        .unwrap()
        .into_iter()
        .find(|f| f.remote_id == "other")
        .unwrap()
        .id;
    store.apply(folder, &upserts(&[("old", 10)], "s1")).unwrap();
    store.apply(other, &upserts(&[("first", 10)], "o1")).unwrap();
    let mut read = upserts(&[("read", 20)], "s2");
    if let Change::Upsert(h) = &mut read.changes[0] {
        h.unread = false;
    }
    store.apply(folder, &read).unwrap();
    store.apply(other, &upserts(&[("elsewhere", 30)], "o2")).unwrap();

    assert_eq!(arrived_ids(&store), Vec::<String>::new());
}

#[test]
fn the_unread_count_is_every_inbox_unread_message() {
    let store = store();
    let first = exchange(&store);
    let second = exchange(&store);
    let a = inbox(&store, first);
    let b = inbox(&store, second);
    store.apply(a, &upserts(&[("x", 10), ("y", 11)], "s")).unwrap();
    store.apply(b, &upserts(&[("z", 20)], "s")).unwrap();
    let read = store.list(&Query::Folder(a), false, 10).unwrap().0[0].id;
    store.set_flags(&[read], Some(false), None).unwrap();

    assert_eq!(store.inbox_unread().unwrap(), 2);
}

#[test]
fn the_agents_activity_adds_up_each_kind_since_a_time() {
    let store = store();
    store.log_activity(100, "movida", 14, "mover 14 → Assinaturas").unwrap();
    store.log_activity(200, "movida", 2, "arquivar 2").unwrap();
    store.log_activity(250, "busca", 1, "buscar disney").unwrap();
    store.log_activity(50, "busca", 1, "buscar antes").unwrap();

    assert_eq!(
        store.activity_totals(100).unwrap(),
        [("busca".to_owned(), 1), ("movida".to_owned(), 16)]
    );
}

#[test]
fn the_agents_activity_lists_the_newest_first() {
    let store = store();
    store.log_activity(100, "busca", 1, "buscar a").unwrap();
    store
        .log_activity(200, "rascunho", 1, "rascunho --responder 9")
        .unwrap();

    let lines: Vec<String> = store.activity(10).unwrap().into_iter().map(|a| a.line).collect();

    assert_eq!(lines, ["rascunho --responder 9", "buscar a"]);
}

fn alert(account_id: Option<i64>, once: bool) -> NewAlert {
    NewAlert {
        account_id,
        name: "Pedidos".into(),
        conditions: Conditions {
            when: Terms {
                subject: vec!["pedido".into()],
                ..Terms::default()
            },
            ..Conditions::default()
        },
        target: Target::Hangar { session: "loja".into() },
        once,
        created: 0,
    }
}

fn candidates(store: &Store) -> Vec<String> {
    store
        .alert_candidates()
        .unwrap()
        .into_iter()
        .map(|m| m.remote_id)
        .collect()
}

/// An account in step with its server, with an inbox, Sent and a folder of the person's, and an alert on it.
fn watched() -> (Store, i64, impl Fn(&Store, &str) -> i64) {
    let store = store();
    let account = exchange(&store);
    store
        .replace_folders(
            account,
            &[
                remote("in", None, Some(Role::Inbox)),
                remote("sent", None, Some(Role::Sent)),
                remote("filed", None, None),
            ],
        )
        .unwrap();
    let id = move |store: &Store, name: &str| {
        let all = store.folders(Some(account)).unwrap();
        all.into_iter().find(|f| f.remote_id == name).unwrap().id
    };
    for name in ["in", "sent", "filed"] {
        let folder = id(&store, name);
        store.apply(folder, &upserts(&[("old", 10)], "s1")).unwrap();
    }
    store.add_alert(&alert(Some(account), false)).unwrap();
    (store, account, id)
}

/// Long after any test runs: what the server received since the folder was last in step.
const LATER: i64 = 32_000_000_000;

#[test]
fn an_alert_reads_back_as_it_was_kept() {
    let store = store();
    let account = exchange(&store);
    let new = alert(Some(account), true);

    let id = store.add_alert(&new).unwrap();

    let kept = store.alerts().unwrap();
    assert_eq!((kept[0].id, &kept[0].alert, kept[0].active), (id, &new, true));
}

#[test]
fn new_mail_in_any_folder_but_sent_waits_for_the_alerts() {
    let (store, _, id) = watched();
    for (folder, message) in [("in", "a"), ("sent", "b"), ("filed", "c")] {
        store
            .apply(id(&store, folder), &upserts(&[(message, LATER)], "s2"))
            .unwrap();
    }

    assert_eq!(candidates(&store), ["a", "c"]);
}

#[test]
fn nothing_waits_while_no_alert_is_on_for_the_account() {
    let store = store();
    let account = exchange(&store);
    let other = exchange(&store);
    let folder = inbox(&store, account);
    store.add_alert(&alert(Some(other), false)).unwrap();
    store.apply(folder, &upserts(&[("old", 10)], "s1")).unwrap();
    store.apply(folder, &upserts(&[("new", LATER)], "s2")).unwrap();

    assert_eq!(candidates(&store), Vec::<String>::new());
}

#[test]
fn the_first_sync_of_an_account_is_no_news_to_the_alerts() {
    let store = store();
    store.add_alert(&alert(None, false)).unwrap();
    let account = exchange(&store);
    let folder = inbox(&store, account);
    store.apply(folder, &upserts(&[("a", LATER)], "s1")).unwrap();

    assert_eq!(candidates(&store), Vec::<String>::new());
}

#[test]
fn a_folder_new_on_the_server_brings_only_what_arrived_since_the_last_sync() {
    let (store, account, _) = watched();
    let mut folders = vec![
        remote("in", None, Some(Role::Inbox)),
        remote("sent", None, Some(Role::Sent)),
        remote("filed", None, None),
    ];
    folders.push(remote("filter", None, None));
    store.replace_folders(account, &folders).unwrap();
    let all = store.folders(Some(account)).unwrap();
    let new = all.iter().find(|f| f.remote_id == "filter").unwrap().id;
    store
        .apply(new, &upserts(&[("filed-now", LATER), ("moved-here", 5)], "f1"))
        .unwrap();

    assert_eq!(candidates(&store), ["filed-now"]);
}

#[test]
fn a_sync_started_over_brings_only_what_arrived_meanwhile() {
    for restart in [Restart::SameIds, Restart::NewIds] {
        let (store, _, id) = watched();
        let batch = upserts(&[("old-again", 10), ("meanwhile", LATER)], "r1");
        store.apply_restarted(id(&store, "in"), &batch, restart).unwrap();

        assert_eq!(candidates(&store), ["meanwhile"], "{restart:?}");
    }
}

#[test]
fn mail_from_before_the_account_was_added_is_not_new_for_being_moved() {
    let (store, _, id) = watched();
    store
        .apply(id(&store, "filed"), &upserts(&[("moved", 20)], "s2"))
        .unwrap();

    assert_eq!(candidates(&store), Vec::<String>::new());
}

#[test]
fn a_message_id_is_never_given_to_another_message() {
    let (store, _, id) = watched();
    store.apply(id(&store, "in"), &upserts(&[("a", LATER)], "s2")).unwrap();
    let told = store.alert_candidates().unwrap()[0].id;
    store.remove_messages(&[told]).unwrap();

    store.apply(id(&store, "in"), &upserts(&[("b", LATER)], "s3")).unwrap();

    assert!(store.alert_candidates().unwrap()[0].id > told);
}

#[test]
fn an_alert_with_many_deliveries_does_not_hold_another_back() {
    let (store, account, id) = watched();
    let busy = store.alerts().unwrap()[0].id;
    let other = store.add_alert(&alert(Some(account), false)).unwrap();
    store
        .apply(
            id(&store, "in"),
            &upserts(&[("a", LATER), ("b", LATER), ("c", LATER)], "s2"),
        )
        .unwrap();
    let waiting = store.alert_candidates().unwrap();
    for (n, message) in waiting.iter().enumerate() {
        let mut notices = vec![(busy, "\"busy\"".to_owned())];
        if n == 2 {
            notices.push((other, "\"other\"".to_owned()));
        }
        store.settle_alerts(message, &notices, 100).unwrap();
    }
    let first = store.take_delivery(100).unwrap().unwrap();
    let refused = Outcome::Retry {
        at: 100,
        why: "parado".into(),
    };
    store.finish_delivery(first.id, &refused, 160).unwrap();

    assert_eq!(first.notice, "\"busy\"");
    assert_eq!(store.take_delivery(160).unwrap().unwrap().notice, "\"other\"");
}

#[test]
fn a_message_moved_here_before_its_check_still_waits() {
    let (store, _, id) = watched();
    store.apply(id(&store, "in"), &upserts(&[("a", LATER)], "s2")).unwrap();
    let message = store.alert_candidates().unwrap()[0].id;

    store.move_message(message, id(&store, "filed"), "moved").unwrap();

    assert_eq!(candidates(&store), ["moved"]);
}

#[test]
fn a_message_is_told_once_per_alert_though_it_is_listed_again() {
    let (store, _, id) = watched();
    let alert = store.alerts().unwrap()[0].id;
    let named = |remote: &str| {
        let mut batch = upserts(&[(remote, LATER)], remote);
        if let Change::Upsert(h) = &mut batch.changes[0] {
            h.message_id = "one@example.com".into();
        }
        batch
    };
    for (folder, remote) in [("in", "a"), ("filed", "b")] {
        store.apply(id(&store, folder), &named(remote)).unwrap();
        let message = store.alert_candidates().unwrap().remove(0);
        store.settle_alerts(&message, &[(alert, "{}".into())], 100).unwrap();
    }

    assert_eq!(store.alert_record(alert).unwrap().waiting, 1);
    assert_eq!(candidates(&store), Vec::<String>::new());
}

#[test]
fn a_one_time_alert_takes_only_its_first_message() {
    let (store, account, id) = watched();
    let once = store.add_alert(&alert(Some(account), true)).unwrap();
    store
        .apply(id(&store, "in"), &upserts(&[("a", LATER), ("b", LATER + 1)], "s2"))
        .unwrap();
    for message in store.alert_candidates().unwrap() {
        store.settle_alerts(&message, &[(once, "{}".into())], 100).unwrap();
    }

    assert_eq!(store.alert_record(once).unwrap().waiting, 1);
    assert!(!store.alerts().unwrap().iter().any(|a| a.id == once && a.active));
}

#[test]
fn a_delivery_waits_for_its_next_try_and_keeps_why_it_failed() {
    let (store, _, id) = watched();
    let alert = store.alerts().unwrap()[0].id;
    store.apply(id(&store, "in"), &upserts(&[("a", LATER)], "s2")).unwrap();
    let message = store.alert_candidates().unwrap().remove(0);
    store.settle_alerts(&message, &[(alert, "{}".into())], 100).unwrap();
    let first = store.take_delivery(100).unwrap().unwrap();
    let retry = Outcome::Retry {
        at: 130,
        why: "fora do ar".into(),
    };
    store.finish_delivery(first.id, &retry, 100).unwrap();

    assert_eq!(store.take_delivery(129).unwrap(), None);
    assert_eq!(store.alert_record(alert).unwrap().error, "fora do ar");
    let second = store.take_delivery(130).unwrap().unwrap();
    assert_eq!(second.attempts, 2);
    store.finish_delivery(second.id, &Outcome::Delivered, 131).unwrap();
    let record = store.alert_record(alert).unwrap();
    assert_eq!(
        (record.delivered, record.last, record.error.as_str()),
        (1, Some(131), "")
    );
}

#[test]
fn a_delivery_cut_short_is_not_taken_again() {
    let (store, _, id) = watched();
    let alert = store.alerts().unwrap()[0].id;
    store.apply(id(&store, "in"), &upserts(&[("a", LATER)], "s2")).unwrap();
    let message = store.alert_candidates().unwrap().remove(0);
    store.settle_alerts(&message, &[(alert, "{}".into())], 100).unwrap();
    store.take_delivery(100).unwrap();

    store.end_interrupted_deliveries("interrompida").unwrap();

    assert_eq!(store.take_delivery(i64::MAX).unwrap(), None);
    assert_eq!(store.alert_record(alert).unwrap().failed, 1);
}
