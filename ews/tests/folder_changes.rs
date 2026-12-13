//! Creating, renaming and deleting the mailbox's own folders, against replies shaped as Exchange 2016 writes them.

use pmail_ews::Error;
use pmail_ews::soap::{self, Place};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn a_new_folder_is_a_mail_folder_under_its_parent() {
    let xml = soap::create_folder(&Place::Id("AQMk-parent"), "Viagens & férias");
    assert!(xml.contains(r#"<m:ParentFolderId><t:FolderId Id="AQMk-parent"/></m:ParentFolderId>"#));
    assert!(xml.contains("<t:FolderClass>IPF.Note</t:FolderClass>"));
    assert!(xml.contains("<t:DisplayName>Viagens &amp; férias</t:DisplayName>"));
}

#[test]
fn a_top_folder_goes_under_the_mailbox_root() {
    let xml = soap::create_folder(&Place::Known("msgfolderroot"), "Projetos");
    assert!(xml.contains(r#"<m:ParentFolderId><t:DistinguishedFolderId Id="msgfolderroot"/></m:ParentFolderId>"#));
}

#[test]
fn the_created_folder_id_is_read_from_the_reply() {
    assert_eq!(
        soap::parse_created_folder(&fixture("folder-created.xml")).unwrap(),
        "AQMk-new"
    );
}

#[test]
fn a_name_already_taken_says_so_in_the_app_language() {
    let Err(Error::Server(why)) = soap::parse_created_folder(&fixture("folder-exists.xml")) else {
        panic!("expected a refusal");
    };
    assert_eq!(why, "já existe uma pasta com esse nome");
}

#[test]
fn renaming_sets_the_display_name() {
    let xml = soap::rename_folder("AQMk-old", "Notas <2026>");
    assert!(xml.contains(r#"<t:FolderChange><t:FolderId Id="AQMk-old"/>"#));
    assert!(xml.contains(r#"<t:SetFolderField><t:FieldURI FieldURI="folder:DisplayName"/>"#));
    assert!(xml.contains("<t:Folder><t:DisplayName>Notas &lt;2026&gt;</t:DisplayName></t:Folder>"));
}

#[test]
fn deleting_moves_the_folder_to_deleted_items() {
    let xml = soap::delete_folder("AQMk-old");
    assert!(xml.contains(r#"<m:DeleteFolder DeleteType="MoveToDeletedItems">"#));
    assert!(xml.contains(r#"<m:FolderIds><t:FolderId Id="AQMk-old"/></m:FolderIds>"#));
}
