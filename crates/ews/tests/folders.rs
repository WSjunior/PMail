//! The mailbox's own folders, which the sidebar lists under the ones every mailbox has.

use pmail_ews::folders::{self, Entry};
use pmail_ews::soap;

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn every_folder_under_the_top_one_is_asked_with_its_parent_and_unread_count() {
    let xml = soap::folders();
    assert!(xml.contains(r#"<m:FindFolder Traversal="Deep">"#));
    assert!(xml.contains(r#"<t:DistinguishedFolderId Id="msgfolderroot"/>"#));
    assert!(xml.contains(r#"<t:FieldURI FieldURI="folder:ParentFolderId"/>"#));
    assert!(xml.contains(r#"<t:FieldURI FieldURI="folder:UnreadCount"/>"#));
}

#[test]
fn the_folders_reply_reads_each_folder() {
    let all = soap::parse_folders(&fixture("folders.xml")).unwrap();
    let acoes = all.iter().find(|f| f.id == "F-acoes").unwrap();
    assert_eq!(
        (acoes.name.as_str(), acoes.parent.as_str(), acoes.unread),
        ("Ações", "F-root", 2)
    );
    assert_eq!(all.len(), 7);
}

#[test]
fn the_known_folders_are_asked_by_name() {
    let xml = soap::known_folders(&["inbox", "sentitems"]);
    assert!(xml.contains(
        r#"<m:FolderIds><t:DistinguishedFolderId Id="inbox"/><t:DistinguishedFolderId Id="sentitems"/></m:FolderIds>"#
    ));
}

#[test]
fn the_known_folders_reply_gives_the_ids_found() {
    assert_eq!(soap::parse_known(&fixture("known.xml")).unwrap(), ["F-inbox", "F-sent"]);
}

fn entries() -> Vec<Entry> {
    let all = soap::parse_folders(&fixture("folders.xml")).unwrap();
    folders::tree(all, &["F-inbox".into(), "F-sent".into()], &[])
}

#[test]
fn the_tree_lists_mail_folders_by_name_with_children_under_their_parent() {
    let names: Vec<(String, u32)> = entries().into_iter().map(|e| (e.name, e.depth)).collect();
    assert_eq!(
        names,
        [
            ("Ações".into(), 0),
            ("A fazer".into(), 1),
            ("Notas fiscais".into(), 0),
            ("Projetos".into(), 0)
        ]
    );
}

#[test]
fn the_tree_keeps_each_folder_unread_count() {
    assert_eq!(entries()[0].unread, 2);
}

#[test]
fn a_folder_deleted_into_the_trash_leaves_the_list_with_its_subfolders() {
    let folder = |id: &str, parent: &str, name: &str| soap::Folder {
        id: id.into(),
        parent: parent.into(),
        name: name.into(),
        class: "IPF.Note".into(),
        unread: 0,
    };
    let all = vec![
        folder("F-trash", "F-root", "Itens Excluídos"),
        folder("F-old", "F-trash", "Antiga"),
        folder("F-old-child", "F-old", "Filha"),
        folder("F-keep", "F-root", "Projetos"),
    ];
    let names: Vec<String> = folders::tree(all, &["F-trash".into()], &["F-trash".into()])
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["Projetos"]);
}
