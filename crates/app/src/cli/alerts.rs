//! `pmail avisos` and `pmail aviso`: the person's alerts for new mail (see [`crate::alerts`]). They run on the
//! profile's store, not on the mailbox the other commands share with the window.

use chrono::{DateTime, Local};
use pmail_core::{Conditions, Target, Terms, clean};
use pmail_store::{Alert, MessageRow, NewAlert, Record};

use super::filters::said;
use super::{Args, Done, Reply, SHOWN, done, text};
use crate::alerts::{Alerts, located};
use crate::source::say;

/// The command that lists the alerts.
pub const LIST: &str = "avisos";
/// The command that makes, tries and removes them.
pub const ONE: &str = "aviso";

pub(super) const ONCE: &str = "--uma-vez";
const COMMAND: &str = "--comando";
const HANGAR: &str = "--hangar";
const CONDITIONS: [&str; 7] = [
    "--conta",
    "--de",
    "--para",
    "--assunto",
    "--exceto-de",
    "--exceto-para",
    "--exceto-assunto",
];

/// How many of the newest messages `testar` looks at, and for how many it asks the server what the store lacks.
const LOOKED: u32 = 2000;
const ASKED: usize = 40;

/// Whether `args` are one of these commands.
#[must_use]
pub fn takes(args: &[String]) -> bool {
    args.first().is_some_and(|first| first == LIST || first == ONE)
}

/// Whether `args` make or remove an alert: what the window's assistant, which reads third parties' mail with only
/// `pmail` to work with, may not do, and what needs [`crate::alerts::consent`].
#[must_use]
pub fn changes(args: &[String]) -> bool {
    args.first().is_some_and(|first| first == ONE) && args.iter().any(|word| word == "criar" || word == "apagar")
}

/// The answer to a change asked without writing in the profile.
#[must_use]
pub fn unproved() -> Reply {
    text("erro: só cria ou apaga avisos quem pode escrever na pasta do perfil do PMail").failed()
}

/// Runs the command `args` at `now`, in Unix seconds.
#[must_use]
pub fn run(args: &[String], alerts: &Alerts, now: i64) -> Reply {
    let rest = args.get(1..).unwrap_or_default();
    // What follows the program is its own, options included.
    let (own, program) = match rest.iter().position(|word| word == COMMAND) {
        Some(at) => (&rest[..at], Some(&rest[at + 1..])),
        None => (rest, None),
    };
    let parsed = Args::parse(own);
    let result = if args.first().is_some_and(|first| first == LIST) {
        list(alerts, &parsed)
    } else {
        match parsed.words.split_first() {
            Some((verb, [])) if verb == "criar" => create(alerts, &parsed, program, now),
            Some((verb, ids)) if verb == "testar" && program.is_none() => test(alerts, &parsed, ids),
            Some((verb, ids)) if verb == "apagar" && program.is_none() && !ids.is_empty() => {
                remove(alerts, &parsed, ids)
            }
            _ => Err(
                "pmail aviso criar <condições> --hangar <sessão> ou --comando <programa>, pmail aviso testar \
                      <id>, ou pmail aviso apagar <id>..."
                    .into(),
            ),
        }
    };
    result.unwrap_or_else(|error| text(&format!("erro: {error}")).failed())
}

impl Reply {
    fn failed(self) -> Self {
        Self { ok: false, ..self }
    }
}

fn account(alerts: &Alerts, name: &str) -> Result<i64, String> {
    alerts
        .store()
        .accounts()
        .map_err(say)?
        .into_iter()
        .find(|a| a.name.eq_ignore_ascii_case(name.trim()))
        .map(|a| a.id)
        .ok_or_else(|| format!("conta não encontrada: {name}. Veja pmail contas."))
}

/// The account and the conditions the options say.
fn conditions(alerts: &Alerts, args: &Args) -> Result<(Option<i64>, Conditions), String> {
    let account = args.get("--conta").map(|name| account(alerts, name)).transpose()?;
    let when = Terms {
        from: args.all("--de"),
        to: args.all("--para"),
        subject: args.all("--assunto"),
    };
    if when.is_empty() {
        return Err("um aviso sem condição pegaria toda mensagem: use --de, --para ou --assunto".into());
    }
    let unless = Terms {
        from: args.all("--exceto-de"),
        to: args.all("--exceto-para"),
        subject: args.all("--exceto-assunto"),
    };
    Ok((account, Conditions { when, unless }))
}

fn words(conditions: &Conditions) -> String {
    let mut all = said(&conditions.when, "");
    all.extend(said(&conditions.unless, "exceto "));
    all.join("; ")
}

fn create(alerts: &Alerts, args: &Args, program: Option<&[String]>, now: i64) -> Result<Reply, String> {
    args.only(&[CONDITIONS.as_slice(), &["--nome", ONCE, HANGAR]].concat())?;
    let (account_id, conditions) = conditions(alerts, args)?;
    let target = match (args.get(HANGAR), program) {
        (Some(session), None) => {
            let session = session.trim();
            // hangar-send would read it as an option of its own.
            if session.starts_with('-') || session.contains(char::is_whitespace) {
                return Err(format!("nome de sessão inválido: {session}"));
            }
            Target::Hangar {
                session: session.to_owned(),
            }
        }
        (None, Some(words)) => Target::Command { argv: words.to_vec() },
        _ => return Err("diga a quem avisar: --hangar <sessão>, ou --comando <programa> [argumento]...".into()),
    };
    located(&target)?;
    let id = alerts
        .store()
        .add_alert(&NewAlert {
            account_id,
            name: args
                .get("--nome")
                .map_or_else(|| words(&conditions), |name| name.trim().to_owned()),
            conditions,
            target,
            once: args.get(ONCE).is_some(),
            created: now,
        })
        .map_err(say)?;
    Ok(done(format!("aviso criado: {id}"), Done::Organized, 1))
}

fn remove(alerts: &Alerts, args: &Args, ids: &[String]) -> Result<Reply, String> {
    args.only(&[])?;
    for (gone, id) in ids.iter().enumerate() {
        number(id)
            .and_then(|id| alerts.store().delete_alert(id).map_err(say))
            .map_err(|why| format!("{why} ({gone} de {} apagado(s))", ids.len()))?;
    }
    Ok(done(
        format!("{} aviso(s) apagado(s)", ids.len()),
        Done::Organized,
        ids.len(),
    ))
}

fn number(id: &str) -> Result<i64, String> {
    id.parse()
        .map_err(|_| format!("{id} não é o id de um aviso (pmail avisos)"))
}

fn list(alerts: &Alerts, args: &Args) -> Result<Reply, String> {
    args.only(&[])?;
    if !args.words.is_empty() {
        return Err("pmail avisos não tem argumentos".into());
    }
    let accounts = alerts.store().accounts().map_err(say)?;
    let mut lines = vec!["id\tconta\tnome\tcondições\tdestino\tsituação".to_owned()];
    for kept in alerts.store().alerts().map_err(say)? {
        let record = alerts.store().alert_record(kept.id).map_err(say)?;
        let account = kept.alert.account_id.map_or("todas", |id| {
            accounts.iter().find(|a| a.id == id).map_or("?", |a| a.name.as_str())
        });
        let to = match &kept.alert.target {
            Target::Command { argv } => format!("comando: {}", argv.join(" ")),
            Target::Hangar { session } => format!("hangar: {session}"),
        };
        lines.push(format!(
            "{}\t{account}\t{}\t{}\t{to}\t{}",
            kept.id,
            kept.alert.name,
            words(&kept.alert.conditions),
            state(&kept, &record)
        ));
    }
    Ok(text(&lines.join("\n")))
}

fn stamp(at: i64) -> String {
    DateTime::from_timestamp(at, 0).map_or_default(|at| at.with_timezone(&Local).format("%d/%m/%Y %H:%M").to_string())
}

/// Whether the alert is on, and what became of what it had to tell.
fn state(kept: &Alert, record: &Record) -> String {
    let mut said = vec![match (kept.alert.once, kept.active) {
        (true, true) => "ligado, uma vez só".to_owned(),
        (true, false) => "encerrado, era uma vez só".to_owned(),
        (false, _) => "ligado".to_owned(),
    }];
    if let Some(last) = record.last {
        said.push(format!("{} entregue(s), a última em {}", record.delivered, stamp(last)));
    }
    if record.waiting > 0 {
        let next = record
            .next
            .map_or_default(|at| format!(", nova tentativa em {}", stamp(at)));
        said.push(format!("{} a entregar{next}", record.waiting));
    }
    if record.failed > 0 {
        said.push(format!("{} não entregue(s)", record.failed));
    }
    if !record.error.is_empty() {
        said.push(format!("erro: {}", record.error));
    }
    if !kept.error.is_empty() {
        said.push(kept.error.clone());
    }
    said.join("; ")
}

/// `pmail aviso testar`: the messages kept that an alert, or the conditions given, are for. Tells nobody.
fn test(alerts: &Alerts, args: &Args, ids: &[String]) -> Result<Reply, String> {
    let (account, conditions) = match ids {
        [] => {
            args.only(&[CONDITIONS.as_slice(), &["-n"]].concat())?;
            conditions(alerts, args)?
        }
        [id] => {
            args.only(&["-n"])?;
            let id = number(id)?;
            let kept = alerts
                .store()
                .alerts()
                .map_err(say)?
                .into_iter()
                .find(|a| a.id == id)
                .ok_or_else(|| format!("o aviso {id} não existe"))?;
            (kept.alert.account_id, kept.alert.conditions)
        }
        _ => return Err("teste um aviso de cada vez".into()),
    };
    let shown = args.number("-n", SHOWN)?;
    let looked = alerts.store().received(account, LOOKED).map_err(say)?;
    let (mut found, mut asked, mut unknown) = (Vec::new(), 0, 0);
    let mut why = String::new();
    for message in &looked {
        if found.len() == shown {
            break;
        }
        let known = alerts.known(&conditions, message);
        if known.is_none() && asked == ASKED {
            unknown += 1;
            continue;
        }
        asked += usize::from(known.is_none());
        match known.map_or_else(|| alerts.is_for(&conditions, message), Ok) {
            Ok(true) => found.push(line(message)),
            Ok(false) => {}
            Err(error) => {
                unknown += 1;
                why = format!(" ({error})");
            }
        }
    }
    let mut lines = vec![format!(
        "{} mensagem(ns) entre as {} mais novas; ninguém foi avisado",
        found.len(),
        looked.len()
    )];
    lines.append(&mut found);
    if unknown > 0 {
        lines.push(format!(
            "{unknown} não conferida(s): falta o remetente ou o destinatário, que só o servidor diz{why}"
        ));
    }
    Ok(done(lines.join("\n"), Done::Searched, 1))
}

/// A message's line, as the other lists': id, when, marks, sender and subject.
fn line(m: &MessageRow) -> String {
    let marks = match (m.unread, m.flagged) {
        (true, true) => "ns",
        (true, false) => "n",
        (false, true) => "s",
        (false, false) => "-",
    };
    format!(
        "{}\t{}\t{marks}\t{} <{}>\t{}",
        m.id,
        stamp(m.received),
        clean(&m.from_name, SHORT),
        clean(&m.from_address, SHORT),
        clean(&m.subject, SHORT)
    )
}

/// How much of a name, an address or a subject a line shows.
const SHORT: usize = 200;
