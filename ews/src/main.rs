//! `pmail-ews`: PMail's EWS helper. Each command prints one JSON object on stdout, `{"ok": true, …}` or
//! `{"ok": false, "kind": "…", "error": "…"}`, which the app's data source reads.
//!
//! - `pmail-ews inbox [LIMIT]`: the newest messages, `messages` (default 50).
//! - `pmail-ews send`: sends the JSON on stdin, `{"to", "cc", "subject", "html"}`, the addresses comma-separated.

use std::io::Read;
use std::process::ExitCode;

use pmail_ews::mail::{Mail, addresses};
use pmail_ews::soap::{self, Outgoing};
use pmail_ews::transport::Session;
use pmail_ews::{Error, config};
use serde::Deserialize;
use serde_json::{Value, json};

/// What `send` reads from stdin.
#[derive(Deserialize)]
struct Draft {
    to: String,
    #[serde(default)]
    cc: String,
    #[serde(default)]
    subject: String,
    #[serde(default)]
    html: String,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let reply = match args.first().map(String::as_str) {
        Some("inbox") => inbox(args.get(1).and_then(|n| n.parse().ok()).unwrap_or(50)),
        Some("send") => send(),
        _ => Err(Error::Config(
            "uso: pmail-ews inbox [LIMITE] | pmail-ews send < rascunho.json".into(),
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

fn inbox(limit: u32) -> Result<Value, Error> {
    let session = Session::new(config::load()?);
    let ids = soap::parse_find(&session.post(&soap::find_inbox(limit))?)?;
    let items = if ids.is_empty() {
        Vec::new()
    } else {
        soap::parse_items(&session.post(&soap::get_items(&ids))?)?
    };
    let now = chrono::Local::now();
    let messages: Vec<Mail> = items.into_iter().map(|item| Mail::new(item, &now)).collect();
    Ok(json!({ "messages": messages }))
}

fn send() -> Result<Value, Error> {
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|e| Error::Config(format!("stdin: {e}")))?;
    let draft: Draft = serde_json::from_str(&input).map_err(|e| Error::Config(format!("rascunho inválido: {e}")))?;
    let message = Outgoing {
        to: addresses(&draft.to),
        cc: addresses(&draft.cc),
        subject: draft.subject,
        html: draft.html,
    };
    if message.to.is_empty() {
        return Err(Error::Config("o rascunho não tem destinatário".into()));
    }
    let session = Session::new(config::load()?);
    soap::parse_created(&session.post(&soap::send(&message))?)?;
    Ok(json!({}))
}
