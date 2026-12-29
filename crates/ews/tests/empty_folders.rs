//! Which folders may go, asked of the server, and the removal that asks again first.

use std::sync::{Arc, Mutex};

use pmail_ews::client::Client;
use pmail_ews::{Error, folders};

fn reply(name: &str, inside: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><m:R xmlns:m="http://schemas.microsoft.com/exchange/services/2006/messages" xmlns:t="http://schemas.microsoft.com/exchange/services/2006/types"><m:{name} ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode>{inside}</m:{name}></m:R></s:Body></s:Envelope>"#
    )
}

/// A folder `id` named `name` under `parent`, holding (messages, subfolders), with `more` of its fields.
fn folder(id: &str, parent: &str, name: &str, (messages, subfolders): (u32, u32), more: &str) -> String {
    format!(
        r#"<t:Folder><t:FolderId Id="{id}"/><t:ParentFolderId Id="{parent}"/><t:FolderClass>IPF.Note</t:FolderClass><t:DisplayName>{name}</t:DisplayName><t:TotalCount>{messages}</t:TotalCount><t:ChildFolderCount>{subfolders}</t:ChildFolderCount>{more}</t:Folder>"#
    )
}

fn known(name: &str) -> String {
    format!("<t:DistinguishedFolderId>{name}</t:DistinguishedFolderId>")
}

fn tree(folders: &[String]) -> String {
    reply(
        "FindFolderResponseMessage",
        &format!(
            "<m:RootFolder><t:Folders>{}</t:Folders></m:RootFolder>",
            folders.concat()
        ),
    )
}

/// The mailbox, with `old` under `old_parent`.
fn mailbox(old_parent: &str) -> String {
    let hidden = r#"<t:ExtendedProperty><t:ExtendedFieldURI PropertyTag="0x10f4" PropertyType="Boolean"/><t:Value>true</t:Value></t:ExtendedProperty>"#;
    tree(&[
        folder("inbox", "root", "Caixa de Entrada", (0, 0), &known("inbox")),
        folder("sync", "root", "Conflitos", (0, 0), &known("conflicts")),
        folder("set", "root", "Working Set", (0, 0), hidden),
        folder("sent", "root", "Mensagens Enviadas", (0, 0), ""),
        folder("work", "root", "Trabalho", (0, 3), ""),
        folder("full", "work", "Notas", (2, 0), ""),
        folder("own-junk", "work", "Junk", (0, 0), ""),
        folder("ruled", "work", "Builds", (0, 0), ""),
        folder("old", old_parent, "Antiga", (0, 0), ""),
        folder("trash", "root", "Itens Excluídos", (0, 1), &known("deleteditems")),
        folder("gone", "trash", "Jogada fora", (0, 0), ""),
    ])
}

/// One rule that copies to one folder and moves to another.
fn rules() -> String {
    r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><GetInboxRulesResponse ResponseClass="Success" xmlns="http://schemas.microsoft.com/exchange/services/2006/messages"><ResponseCode>NoError</ResponseCode><InboxRules><Rule xmlns="http://schemas.microsoft.com/exchange/services/2006/types"><RuleId>R1</RuleId><DisplayName>Bamboo</DisplayName><Actions><CopyToFolder><FolderId Id="full"/></CopyToFolder><MoveToFolder><FolderId Id="ruled"/></MoveToFolder></Actions></Rule></InboxRules></GetInboxRulesResponse></s:Body></s:Envelope>"#.into()
}

/// A server that moves `old` to `lands` when told to delete it, and the deletes it was asked for.
fn server(lands: &'static str) -> (Client, Arc<Mutex<Vec<String>>>) {
    let deletes = Arc::new(Mutex::new(Vec::new()));
    let asked = deletes.clone();
    let client = Client::with_transport(move |soap: &str| {
        let mut asked = asked.lock().unwrap();
        if soap.contains("<m:GetInboxRules/>") {
            Ok(rules())
        } else if soap.contains("<m:FindFolder") {
            Ok(mailbox(if asked.is_empty() { "work" } else { lands }))
        } else if soap.contains("<m:DeleteFolder") {
            asked.push(soap.to_owned());
            Ok(reply("DeleteFolderResponseMessage", ""))
        } else {
            Err(Error::Http(format!("unexpected request: {soap}")))
        }
    });
    (client, deletes)
}

#[test]
fn only_the_persons_empty_folders_that_no_rule_names_may_go() {
    let uses = server("trash").0.folder_uses().unwrap();

    let free: Vec<(&str, &str)> = uses
        .iter()
        .filter(|f| f.kept().is_none())
        .map(|f| (f.id.as_str(), f.path.as_str()))
        .collect();
    assert_eq!(free, [("own-junk", "Trabalho / Junk"), ("old", "Trabalho / Antiga")]);
    let ruled = uses.iter().find(|f| f.id == "ruled").unwrap();
    assert_eq!(ruled.rules, ["Bamboo"]);
    assert!(uses.iter().all(|f| f.id != "gone"), "already in Deleted Items");
}

#[test]
fn an_empty_folder_goes_to_deleted_items() {
    let (client, deletes) = server("trash");

    client.folder_remove_empty("old").unwrap();

    let deletes = deletes.lock().unwrap();
    assert_eq!(deletes.len(), 1);
    assert!(deletes[0].contains(r#"DeleteType="MoveToDeletedItems""#) && deletes[0].contains(r#"Id="old""#));
}

#[test]
fn a_folder_in_use_is_never_asked_to_be_deleted() {
    let (client, deletes) = server("trash");

    for id in [
        "inbox", "sync", "set", "sent", "work", "full", "ruled", "gone", "nowhere",
    ] {
        assert!(client.folder_remove_empty(id).is_err(), "{id}");
    }

    assert!(deletes.lock().unwrap().is_empty());
}

#[test]
fn a_removal_the_mailbox_does_not_show_is_an_error() {
    assert!(server("work").0.folder_remove_empty("old").is_err());
}

#[test]
fn a_reply_that_leaves_out_what_decides_is_refused() {
    let countless = folder("x", "root", "X", (0, 0), "").replace("<t:TotalCount>0</t:TotalCount>", "");
    let trash = folder("trash", "root", "Itens Excluídos", (0, 0), &known("deleteditems"));

    assert!(folders::parse_uses(&tree(&[trash.clone(), countless]), &[]).is_err());
    let unmarked = folder("inbox", "root", "Caixa de Entrada", (0, 0), "");
    assert!(folders::parse_uses(&tree(&[unmarked]), &[]).is_err());
    assert!(folders::parse_uses(&tree(&[trash]), &[]).is_ok());
}
