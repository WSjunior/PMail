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
//! - `pmail-ews calendar START END`: the calendar's events overlapping the two RFC 3339 instants, `events`, each
//!   with its start and end in UTC as the server wrote them.
//!
//! Each command is a [`Client`] call; this file only reads the arguments and prints the answer.

use std::io::Read;
use std::process::ExitCode;

use chrono::{DateTime, Utc};
use pmail_ews::client::{self, Action, Client, Draft};
use pmail_ews::soap::Respond;
use pmail_ews::{Error, config, html};
use serde::Deserialize;
use serde_json::{Value, json};

/// What `send` reads from stdin.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Compose {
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
        (Some("calendar"), Some(start), Some(end)) => calendar(start, end),
        _ => Err(Error::Config(
            "uso: pmail-ews list PASTA [LIMITE] | pmail-ews folders | pmail-ews body ID | pmail-ews act AÇÃO IDS | pmail-ews folder new|rename|delete … | pmail-ews account show|test|save < conta.json | pmail-ews send < rascunho.json | pmail-ews calendar INÍCIO FIM".into(),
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
    to_json(&Client::load()?.list(folder, limit)?)
}

fn act(verb: &str, ids: &str) -> Result<Value, Error> {
    let ids: Vec<String> = ids.split(',').filter(|id| !id.is_empty()).map(str::to_owned).collect();
    // The arguments are checked before the account is read, so a wrong call says so even with no account.
    if ids.is_empty() {
        return Err(Error::Config("nenhuma mensagem".into()));
    }
    verb.parse::<Action>()?;
    let ids = Client::load()?.act(verb, &ids)?;
    Ok(json!({ "ids": ids }))
}

fn folders() -> Result<Value, Error> {
    Ok(json!({ "folders": Client::load()?.folders()? }))
}

fn folder(verb: &str, target: &str, name: Option<&str>) -> Result<Value, Error> {
    let name = name.unwrap_or_default();
    if verb != "delete" {
        client::folder_name(name)?;
    }
    let client = Client::load()?;
    match verb {
        "new" => Ok(json!({ "id": client.folder_new(target, name)? })),
        "rename" => client.folder_rename(target, name).map(|()| json!({})),
        "delete" => client.folder_delete(target).map(|()| json!({})),
        _ => Err(Error::Config(format!("ação de pasta desconhecida: {verb}"))),
    }
}

fn account(verb: &str) -> Result<Value, Error> {
    let saved = config::saved()?;
    if verb == "show" {
        return to_json(&config::shown(&saved, &config::secrets(&saved)));
    }
    if verb != "test" && verb != "save" {
        return Err(Error::Config(format!("ação de conta desconhecida: {verb}")));
    }
    let form: config::Form =
        serde_json::from_str(&stdin()?).map_err(|e| Error::Config(format!("conta inválida: {e}")))?;
    let settings = config::settle(form, &saved)?;
    Client::new(config::resolve(&settings)?).check()?;
    if verb == "save" {
        config::save(&config::render(&settings)?)?;
    }
    Ok(json!({}))
}

fn body(id: &str) -> Result<Value, Error> {
    Ok(json!({ "url": html::data_url(&Client::load()?.body(id)?) }))
}

fn send() -> Result<Value, Error> {
    let compose: Compose =
        serde_json::from_str(&stdin()?).map_err(|e| Error::Config(format!("rascunho inválido: {e}")))?;
    let reply = [
        (compose.reply, Respond::Reply),
        (compose.reply_all, Respond::ReplyAll),
        (compose.forward, Respond::Forward),
    ]
    .into_iter()
    .find(|(id, _)| !id.is_empty());
    let draft = Draft {
        to: compose.to,
        cc: compose.cc,
        subject: compose.subject,
        html: compose.html,
        reply,
    };
    draft.check()?;
    Client::load()?.send(draft)?;
    Ok(json!({}))
}

fn calendar(start: &str, end: &str) -> Result<Value, Error> {
    let (start, end) = (instant(start)?, instant(end)?);
    Ok(json!({ "events": Client::load()?.calendar(&start, &end)? }))
}

/// An RFC 3339 instant from the command line.
fn instant(text: &str) -> Result<DateTime<Utc>, Error> {
    DateTime::parse_from_rfc3339(text)
        .map(|at| at.with_timezone(&Utc))
        .map_err(|_| Error::Config(format!("data inválida: {text}")))
}

fn to_json(value: &impl serde::Serialize) -> Result<Value, Error> {
    serde_json::to_value(value).map_err(|e| Error::Config(e.to_string()))
}

fn stdin() -> Result<String, Error> {
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|e| Error::Config(format!("stdin: {e}")))?;
    Ok(input)
}
