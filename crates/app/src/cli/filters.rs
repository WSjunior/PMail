//! `pmail filtros`, `pmail filtro` and `pmail pasta`: the filters each account's server runs on new mail, and the
//! folders they file in.

use super::{Allowed, Args, Done, Reply, done, folder, may_move, text};
use crate::source::{Filter, Folder, Mailbox, NewFilter, Terms};

const DROP_OUTLOOK: &str = "--descartar-regras-do-outlook";
const KEEP: &str = "--manter-na-entrada";

pub fn list(mailbox: &dyn Mailbox, args: &Args) -> Result<Reply, String> {
    args.only(&[])?;
    let wanted = args.words.join(" ");
    let accounts: Vec<String> = mailbox
        .accounts()
        .into_iter()
        .filter(|a| wanted.is_empty() || a.eq_ignore_ascii_case(&wanted))
        .collect();
    if accounts.is_empty() {
        return Err(format!("conta não encontrada: {wanted}. Veja pmail contas."));
    }
    let folders = mailbox.folders()?;
    let mut lines = vec!["id\tconta\tnome\tcondições\tdestino".to_owned()];
    let mut failed = Vec::new();
    for account in accounts {
        match mailbox.filters(&account) {
            Ok(filters) => lines.extend(filters.iter().map(|f| line(f, &account, &folders))),
            Err(why) => failed.push(format!("erro: {account}: {why}")),
        }
    }
    // One account that does not answer hides nothing of the others, and the answer still says it is not whole.
    let ok = failed.is_empty();
    lines.extend(failed);
    Ok(Reply {
        ok,
        ..text(&lines.join("\n"))
    })
}

fn line(filter: &Filter, account: &str, folders: &[Folder]) -> String {
    let mut conditions = said(&filter.when, "");
    conditions.extend(said(&filter.unless, "exceto "));
    conditions.extend(filter.also.iter().cloned());
    let to = folders
        .iter()
        .find(|f| f.id == filter.folder)
        .map_or_else(|| filter.folder.clone(), |f| format!("{} ({})", f.name, f.id));
    let to = match (to.is_empty(), filter.keep) {
        (true, _) => "-".to_owned(),
        (false, true) => format!("{to}, e fica na entrada"),
        (false, false) => to,
    };
    let name = if filter.name.is_empty() { "-" } else { &filter.name };
    let off = if filter.enabled { "" } else { " (desligado)" };
    format!("{}\t{account}\t{name}{off}\t{}\t{to}", filter.id, conditions.join("; "))
}

fn said(terms: &Terms, prefix: &str) -> Vec<String> {
    [("de", &terms.from), ("para", &terms.to), ("assunto", &terms.subject)]
        .into_iter()
        .filter(|(_, words)| !words.is_empty())
        .map(|(field, words)| format!("{prefix}{field}: {}", words.join(" | ")))
        .collect()
}

pub fn change(mailbox: &dyn Mailbox, args: &Args, allowed: Allowed) -> Result<Reply, String> {
    may_move(allowed)?;
    match args.words.split_first() {
        Some((verb, [])) if verb == "criar" => create(mailbox, args),
        Some((verb, ids)) if verb == "apagar" && !ids.is_empty() => {
            args.only(&[DROP_OUTLOOK])?;
            let drop_outlook = args.get(DROP_OUTLOOK).is_some();
            for (gone, id) in ids.iter().enumerate() {
                mailbox
                    .filter_delete(id, drop_outlook)
                    .map_err(|why| format!("{id}: {why} ({gone} de {} apagado(s))", ids.len()))?;
            }
            Ok(done(
                format!("{} filtro(s) apagado(s)", ids.len()),
                Done::Organized,
                ids.len(),
            ))
        }
        _ => Err("pmail filtro criar --pasta <pasta> --de <remetente>, ou pmail filtro apagar <id>...".into()),
    }
}

fn create(mailbox: &dyn Mailbox, args: &Args) -> Result<Reply, String> {
    args.only(&[
        "--pasta",
        "--nome",
        "--de",
        "--para",
        "--assunto",
        "--exceto-de",
        "--exceto-para",
        "--exceto-assunto",
        KEEP,
        DROP_OUTLOOK,
    ])?;
    let when = Terms {
        from: args.all("--de"),
        to: args.all("--para"),
        subject: args.all("--assunto"),
    };
    if when.is_empty() {
        return Err("um filtro sem condição pegaria toda mensagem: use --de, --para ou --assunto".into());
    }
    let to = args.get("--pasta").ok_or("diga onde guardar: --pasta <pasta>")?;
    let folder = folder(mailbox, to)?;
    let name = args.get("--nome").map_or_else(
        || format!("{}: {}", folder.name, said(&when, "").join("; ")),
        str::to_owned,
    );
    let id = mailbox.filter_new(&NewFilter {
        name,
        when,
        unless: Terms {
            from: args.all("--exceto-de"),
            to: args.all("--exceto-para"),
            subject: args.all("--exceto-assunto"),
        },
        folder: folder.id,
        keep: args.get(KEEP).is_some(),
        drop_outlook: args.get(DROP_OUTLOOK).is_some(),
    })?;
    Ok(done(format!("filtro criado: {id}"), Done::Organized, 1))
}

pub fn change_folder(mailbox: &dyn Mailbox, args: &Args, allowed: Allowed) -> Result<Reply, String> {
    may_move(allowed)?;
    let words = match args.words.split_first() {
        Some((verb, [name])) if verb == "criar" => {
            args.only(&["--em"])?;
            let parent = args.get("--em").ok_or("diga onde: --em <conta ou pasta>")?;
            let parent = folder(mailbox, parent)?;
            format!("pasta criada: {}", mailbox.folder_new(Some(&parent.id), name)?)
        }
        Some((verb, [which])) if verb == "renomear" => {
            args.only(&["--nome"])?;
            let name = args.get("--nome").ok_or("diga o nome novo: --nome <novo>")?;
            let renamed = folder(mailbox, which)?;
            if renamed.account {
                return Err(format!("{which} é uma conta, não uma pasta"));
            }
            mailbox.folder_rename(&renamed.id, name)?;
            format!("pasta renomeada: {name}")
        }
        _ => return Err("pmail pasta criar <nome> --em <conta|pasta>, ou renomear <pasta> --nome <novo>".into()),
    };
    Ok(done(words, Done::Organized, 1))
}
