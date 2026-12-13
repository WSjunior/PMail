//! `pmail-ews`: PMail's EWS helper. Each command prints one JSON object on stdout, `{"ok": true, …}` or
//! `{"ok": false, "kind": "…", "error": "…"}`, which the app's data source reads.
//!
//! - `pmail-ews list FOLDER [LIMIT]`: a folder's newest messages, `messages` (default 50), and `more` when older
//!   ones are left. FOLDER is `inbox`, `sentitems`, `drafts`, `deleteditems`, `junkemail`, `archive`, or
//!   `id:` and a folder id from `folders`.
//! - `pmail-ews folders`: the mailbox's own mail folders, `folders`, each with its depth and unread count, in the
//!   sidebar's order; the ones the sidebar has a row for (Inbox, Sent, Archive…) are left out.
//! - `pmail-ews body ID`: the message's HTML as the page the reading pane shows, `url`, a `data:` URL: cleaned of
//!   scripts and redirects, its inline pictures drawn from its attachments.
//! - `pmail-ews act VERB IDS`: `read`, `unread`, `flag`, `unflag`, `delete` (at once, without Deleted Items), or a
//!   move, `archive`, `trash`, `inbox` or `move:` and a folder id, on the comma-separated message ids.
//! - `pmail-ews folder new PARENT NAME`: a mail folder under PARENT, `root` (beside the inbox) or a folder id; its
//!   `id`. `pmail-ews folder rename ID NAME` renames one, `pmail-ews folder delete ID` moves it to Deleted Items.
//! - `pmail-ews account show`: the saved account as the server settings show it, never its password.
//!   `pmail-ews account test` signs in with the form on stdin, `{"url", "username", "password"}`, an empty password
//!   keeping the saved one or the saved secrets command; `pmail-ews account save` does the same and then writes the
//!   account file.
//! - `pmail-ews send`: sends the JSON on stdin, `{"to", "cc", "subject", "html"}`, the addresses comma-separated;
//!   with `"reply"`, `"replyAll"` or `"forward"` set to a message id, it answers or forwards that message.

use std::io::Read;
use std::process::ExitCode;

use pmail_ews::mail::{Mail, addresses};
use pmail_ews::soap::{self, Change, Outgoing, Place, Reference, Respond};
use pmail_ews::transport::Session;
use pmail_ews::{Error, config, folders, html};
use serde::Deserialize;
use serde_json::{Value, json};

/// The folder Outlook archives to, a top folder beside the inbox rather than one Exchange names.
const ARCHIVE: &str = "Archive";

/// What `send` reads from stdin.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Draft {
    to: String,
    #[serde(default)]
    cc: String,
    #[serde(default)]
    subject: String,
    #[serde(default)]
    html: String,
    #[serde(default)]
    reply: String,
    #[serde(default)]
    reply_all: String,
    #[serde(default)]
    forward: String,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(String::as_str);
    let reply = match (arg(0), arg(1), arg(2)) {
        (Some("list"), Some(folder), limit) => list(folder, limit.and_then(|n| n.parse().ok()).unwrap_or(50)),
        (Some("act"), Some(verb), Some(ids)) => act(verb, ids),
        (Some("send"), ..) => send(),
        (Some("folders"), ..) => folders(),
        (Some("body"), Some(id), _) => body(id),
        (Some("folder"), Some(verb), Some(target)) => folder(verb, target, arg(3)),
        (Some("account"), Some(verb), _) => account(verb),
        _ => Err(Error::Config(
            "uso: pmail-ews list PASTA [LIMITE] | pmail-ews folders | pmail-ews body ID | pmail-ews act AÇÃO IDS | pmail-ews folder new|rename|delete … | pmail-ews account show|test|save < conta.json | pmail-ews send < rascunho.json".into(),
        )),
    };
    let (value, code) = match reply {
        Ok(mut value) => {
            value["ok"] = true.into();
            (value, ExitCode::SUCCESS)
        }
        Err(e) => (
            json!({ "ok": false, "kind": e.kind(), "error": e.to_string() }),
            ExitCode::FAILURE,
        ),
    };
    println!("{value}");
    code
}

fn list(folder: &str, limit: u32) -> Result<Value, Error> {
    let session = Session::new(config::load()?);
    let archive;
    let place = match folder {
        "inbox" | "sentitems" | "drafts" | "deleteditems" | "junkemail" => Place::Known(folder),
        "archive" => match archive_id(&session)? {
            Some(id) => {
                archive = id;
                Place::Id(&archive)
            }
            // A mailbox nobody archived from yet has no Archive: an empty folder, not an error.
            None => return Ok(json!({ "messages": [], "more": false })),
        },
        _ => match folder.strip_prefix("id:") {
            Some(id) if !id.is_empty() => Place::Id(id),
            _ => return Err(Error::Config(format!("pasta desconhecida: {folder}"))),
        },
    };
    let page = soap::parse_find(&session.post(&soap::find(&place, limit))?)?;
    let items = if page.ids.is_empty() {
        Vec::new()
    } else {
        soap::parse_items(&session.post(&soap::get_items(&page.ids))?)?
    };
    let now = chrono::Local::now();
    let messages: Vec<Mail> = items
        .into_iter()
        .map(|mut item| {
            // The Sent folder lists whom each message went to.
            if folder == "sentitems" {
                item.from_name = std::mem::take(&mut item.to_name);
                item.from_address = std::mem::take(&mut item.to_address);
            }
            Mail::new(item, &now)
        })
        .collect();
    Ok(json!({ "messages": messages, "more": page.more }))
}

fn act(verb: &str, ids: &str) -> Result<Value, Error> {
    let ids: Vec<String> = ids.split(',').filter(|id| !id.is_empty()).map(str::to_owned).collect();
    if ids.is_empty() {
        return Err(Error::Config("nenhuma mensagem".into()));
    }
    let change = match verb {
        "read" => Some(Change::Read(true)),
        "unread" => Some(Change::Read(false)),
        "flag" => Some(Change::Flag(true)),
        "unflag" => Some(Change::Flag(false)),
        "archive" | "trash" | "inbox" | "delete" => None,
        _ if verb.strip_prefix("move:").is_some_and(|id| !id.is_empty()) => None,
        _ => return Err(Error::Config(format!("ação desconhecida: {verb}"))),
    };
    let session = Session::new(config::load()?);
    if let Some(change) = change {
        soap::parse_done(&session.post(&soap::update(&ids, change))?, "UpdateItemResponseMessage")?;
        return Ok(json!({}));
    }
    if verb == "delete" {
        soap::parse_done(&session.post(&soap::delete_items(&ids))?, "DeleteItemResponseMessage")?;
        return Ok(json!({}));
    }
    let archive;
    let to = match verb {
        "trash" => Place::Known("deleteditems"),
        "inbox" => Place::Known("inbox"),
        _ if verb.starts_with("move:") => Place::Id(&verb["move:".len()..]),
        _ => {
            archive =
                archive_id(&session)?.ok_or_else(|| Error::Server(format!("a caixa não tem a pasta {ARCHIVE}")))?;
            Place::Id(&archive)
        }
    };
    soap::parse_done(&session.post(&soap::move_items(&ids, &to))?, "MoveItemResponseMessage")?;
    Ok(json!({}))
}

fn folders() -> Result<Value, Error> {
    let session = Session::new(config::load()?);
    // Deleted Items comes first: every mailbox has it, so it is the first id answered.
    let mut hidden = soap::parse_known(&session.post(&soap::known_folders(&[
        "deleteditems",
        "inbox",
        "sentitems",
        "drafts",
        "junkemail",
        "outbox",
    ]))?)?;
    hidden.extend(archive_id(&session)?);
    let all = soap::parse_folders(&session.post(&soap::folders())?)?;
    let gone: Vec<String> = hidden.first().cloned().into_iter().collect();
    Ok(json!({ "folders": folders::tree(all, &hidden, &gone) }))
}

fn folder(verb: &str, target: &str, name: Option<&str>) -> Result<Value, Error> {
    let name = name.map_or_default(str::trim);
    if verb != "delete" && name.is_empty() {
        return Err(Error::Config("a pasta precisa de um nome".into()));
    }
    let session = Session::new(config::load()?);
    match verb {
        "new" => {
            let parent = if target == "root" {
                Place::Known("msgfolderroot")
            } else {
                Place::Id(target)
            };
            let id = soap::parse_created_folder(&session.post(&soap::create_folder(&parent, name))?)?;
            Ok(json!({ "id": id }))
        }
        "rename" => {
            soap::parse_done(
                &session.post(&soap::rename_folder(target, name))?,
                "UpdateFolderResponseMessage",
            )?;
            Ok(json!({}))
        }
        "delete" => {
            soap::parse_done(
                &session.post(&soap::delete_folder(target))?,
                "DeleteFolderResponseMessage",
            )?;
            Ok(json!({}))
        }
        _ => Err(Error::Config(format!("ação de pasta desconhecida: {verb}"))),
    }
}

fn account(verb: &str) -> Result<Value, Error> {
    let saved = config::saved()?;
    if verb == "show" {
        return serde_json::to_value(config::shown(&saved, &config::secrets(&saved)))
            .map_err(|e| Error::Config(e.to_string()));
    }
    if verb != "test" && verb != "save" {
        return Err(Error::Config(format!("ação de conta desconhecida: {verb}")));
    }
    let form: config::Form =
        serde_json::from_str(&stdin()?).map_err(|e| Error::Config(format!("conta inválida: {e}")))?;
    let settings = config::settle(form, &saved)?;
    // Signing in reads the inbox's newest message: the cheapest call that needs the user, the password and the mailbox.
    let session = Session::new(config::resolve(&settings)?);
    soap::parse_find(&session.post(&soap::find(&Place::Known("inbox"), 1))?)?;
    if verb == "save" {
        config::save(&config::render(&settings)?)?;
    }
    Ok(json!({}))
}

fn stdin() -> Result<String, Error> {
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|e| Error::Config(format!("stdin: {e}")))?;
    Ok(input)
}

fn body(id: &str) -> Result<Value, Error> {
    let session = Session::new(config::load()?);
    let body = soap::parse_body(&session.post(&soap::get_body(id))?)?;
    let pictures = if body.inline.is_empty() {
        Vec::new()
    } else {
        soap::parse_attachments(&session.post(&soap::get_attachments(&body.inline))?)?
    };
    Ok(json!({ "url": html::data_url(&html::page(&body.html, &pictures)) }))
}

fn archive_id(session: &Session) -> Result<Option<String>, Error> {
    soap::parse_folder(&session.post(&soap::find_folder(ARCHIVE))?)
}

fn send() -> Result<Value, Error> {
    let draft: Draft = serde_json::from_str(&stdin()?).map_err(|e| Error::Config(format!("rascunho inválido: {e}")))?;
    if addresses(&draft.to).is_empty() {
        return Err(Error::Config("o rascunho não tem destinatário".into()));
    }
    let respond = [
        (draft.reply, Respond::Reply),
        (draft.reply_all, Respond::ReplyAll),
        (draft.forward, Respond::Forward),
    ]
    .into_iter()
    .find(|(id, _)| !id.is_empty());
    let session = Session::new(config::load()?);
    let reference = match respond {
        Some((id, respond)) => Some(Reference {
            change_key: soap::parse_change_key(&session.post(&soap::change_key(&id))?)?,
            respond,
            id,
        }),
        None => None,
    };
    let message = Outgoing {
        to: addresses(&draft.to),
        cc: addresses(&draft.cc),
        subject: draft.subject,
        html: draft.html,
        reference,
    };
    soap::parse_created(&session.post(&soap::send(&message))?)?;
    Ok(json!({}))
}
