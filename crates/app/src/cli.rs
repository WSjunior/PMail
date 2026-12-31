//! The `pmail` commands an agent (or a person in a terminal) runs on the mail: list, search, read, move, draft and
//! send. Each answers a few lines of plain text, cheap for an agent to read; the service carries them out over its
//! own mailbox (see `service.rs`).
//!
//! Message lines are tab-separated: `id`, when it arrived, its marks (`n` unread, `s` flagged), the sender and the
//! subject. Ids are the ones every other command takes.

pub mod admin;
pub mod alerts;
mod filters;
mod phones;
mod sign_in;

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveTime};
use pmail_core::Message;

pub use sign_in::SignIn;

use crate::desktop::autostart;
use crate::organization::Organizations;
use crate::source::{Act, Draft, Folder, Mailbox, Place, Respond};

/// What the settings let an agent do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allowed {
    /// Send mail; without it "enviar" becomes a draft for the person to check.
    pub send: bool,
    /// Move, archive and delete (always to the trash).
    pub move_delete: bool,
    /// Read and change the Exchange organization and its directory (`pmail admin`).
    pub admin: bool,
}

/// A command's answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reply {
    pub text: String,
    pub ok: bool,
    /// A message to open in the compose sheet, for the person to check and send.
    pub compose: Option<Draft>,
    /// What the command did, for the agents' activity: the kind and how many of it (messages moved or marked; one
    /// search, reading, draft or sending).
    pub done: Option<(Done, usize)>,
}

/// The kinds of work the activity counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Done {
    Searched,
    Read,
    Moved,
    Marked,
    /// A filter or a folder made, renamed or removed, or a contact cleaned.
    Organized,
    Drafted,
    Sent,
    /// A `pmail admin` command.
    Administered,
}

impl Done {
    /// The word the activity's log keeps.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Searched => "busca",
            Self::Read => "leitura",
            Self::Moved => "movida",
            Self::Marked => "marcada",
            Self::Organized => "organização",
            Self::Drafted => "rascunho",
            Self::Sent => "envio",
            Self::Administered => "administração",
        }
    }
}

/// The commands, for `pmail ajuda` and for an unknown one.
pub const HELP: &str = "\
pmail: o seu e-mail pelo terminal. Os comandos rodam no serviço do PMail, que começa sozinho sem abrir
a janela; só pmail sem comando, rascunho e enviar sem permissão de envio abrem a janela.

  pmail contas                         contas configuradas
  pmail pastas                         pastas, com id, não lidas e total
  pmail pastas vazias <conta>          pastas sem mensagem no servidor: quais podem sair e por que as outras ficam
  pmail pasta apagar <pasta>...        manda para os itens excluídos a pasta sua, vazia, sem subpasta e sem
                                       filtro; o servidor é consultado na hora
  pmail pasta criar <nome> --em <conta|pasta>
  pmail pasta renomear <pasta> --nome <novo>
  pmail filtros [conta]                filtros que o servidor aplica às mensagens novas
  pmail filtro criar --pasta <pasta> [--de A]... [--para A]... [--assunto S]...
                     [--exceto-de A]... [--exceto-para A]... [--exceto-assunto S]...
                     [--nome N] [--manter-na-entrada]
                                       guarda na pasta o que chegar: opção repetida é \"ou\", opções
                                       diferentes são \"e\"; vale na conta da pasta
  pmail filtro apagar <id>...          tira o filtro; as mensagens ficam onde estão
  pmail avisos                         avisos que o PMail dá a outro programa quando chega mensagem, e as entregas
  pmail aviso criar [--conta C] [--de A]... [--para A]... [--assunto S]...
                    [--exceto-de A]... [--exceto-para A]... [--exceto-assunto S]...
                    [--nome N] [--uma-vez] (--hangar <sessão> | --comando <programa> [argumento]...)
                                       condições como as do filtro, em qualquer pasta. --hangar manda uma linha
                                       à sessão; --comando, sempre por último, roda o programa sem shell, com
                                       os dados da mensagem em JSON na entrada padrão; ele tem um minuto
                                       para sair com 0, e outra saída é tentada de novo por cerca de uma hora
  pmail aviso testar <id>|<condições> [-n 20]
                                       mensagens da caixa que o aviso pegaria, sem avisar ninguém
  pmail aviso apagar <id>...
  pmail contatos duplicados <conta>    telefones repetidos no mesmo contato: o que fica e o que sai (não altera)
  pmail contatos limpar <id>...        tira os repetidos desses contatos e confere que o resto não mudou
  pmail entrar <conta>                 refaz o login de uma conta Google: responde o endereço para abrir
  pmail entrar                         como ficou o último login
  pmail listar [onde] [-n 20] [--nao-lidas]
                                       mensagens: entrada (padrão), sinalizados, enviados,
                                       arquivo, lixeira, uma conta ou uma pasta (nome ou id)
  pmail buscar <palavras> [-n 20]      busca em remetente, assunto e texto
  pmail ler <id> [--max 4000]          cabeçalhos e texto de uma mensagem
  pmail mover <id>... --para <pasta>   move para uma pasta (nome ou id), arquivo, lixeira ou entrada
  pmail arquivar <id>...               move para o arquivo
  pmail apagar <id>...                 move para a lixeira (nunca apaga de vez)
  pmail marcar <id>... lida|nao-lida|sinalizada|sem-sinal
  pmail rascunho [--para A] [--cc A] [--assunto S] [--texto T]
                 [--responder ID | --responder-todos ID | --encaminhar ID]
                                       abre a mensagem no PMail para conferir e enviar
  pmail enviar   (os mesmos argumentos) envia, se os Ajustes deixarem; senão vira rascunho
  pmail agenda [AAAA-MM-DD] [--dias 7] compromissos a partir do dia
  pmail admin ...                      o Exchange e o AD da organização (veja pmail admin ajuda)

Linhas de mensagem: id, data, marcas (n = não lida, s = sinalizada), remetente e assunto,
separados por tabulação.";

/// How many messages a list shows when the command does not say.
const SHOWN: usize = 20;

/// How much of a message's text `ler` shows when the command does not say.
const READ_CHARS: usize = 4000;

/// The commands [`run`] knows.
const COMMANDS: &[&str] = &[
    "contas",
    "pastas",
    "pasta",
    "contatos",
    "filtros",
    "filtro",
    "listar",
    "buscar",
    "ler",
    "mover",
    "arquivar",
    "apagar",
    "marcar",
    "rascunho",
    "enviar",
    "agenda",
    "admin",
    SIGN_IN,
    alerts::LIST,
    alerts::ONE,
];

/// The command [`SignIn`] runs, on the accounts rather than the mailbox.
pub const SIGN_IN: &str = "entrar";

/// What a launch's arguments ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    Window,
    /// The window over the sample mailbox.
    Sample,
    Background,
    Headless,
    /// One of the commands, run in the service.
    Command,
    Help,
    Version,
    /// A word that means nothing: the launch ends there, as a window would surprise whoever typed it.
    Unknown(String),
}

/// What the arguments `args`, without the program's name, ask for.
#[must_use]
pub fn launch(args: &[String]) -> Launch {
    let Some(first) = args.first() else {
        return Launch::Window;
    };
    match first.as_str() {
        "ajuda" | "help" | "--help" | "-h" => Launch::Help,
        "--version" | "-V" => Launch::Version,
        "--sample" => Launch::Sample,
        "--headless" => Launch::Headless,
        autostart::BACKGROUND => Launch::Background,
        word if COMMANDS.contains(&word) => Launch::Command,
        word => Launch::Unknown(word.to_owned()),
    }
}

/// Runs the command `args` (without the program's name) on `mailbox`, or on the `organizations` for `admin`.
#[must_use]
pub fn run(args: &[String], mailbox: &dyn Mailbox, organizations: &dyn Organizations, allowed: Allowed) -> Reply {
    let Some((command, rest)) = args.split_first() else {
        return text(HELP);
    };
    let parsed = Args::parse(rest);
    let result = match command.as_str() {
        "ajuda" | "--help" | "-h" | "help" => Ok(text(HELP)),
        "contas" => Ok(text(&mailbox.accounts().join("\n"))),
        "pastas" => match parsed.words.split_first() {
            None => folders(mailbox),
            Some((word, account)) if word == "vazias" => filters::empty_folders(mailbox, &account.join(" ")),
            Some(_) => Err("pmail pastas, ou pmail pastas vazias <conta>".into()),
        },
        "contatos" => phones::run(mailbox, &parsed, allowed),
        "pasta" => filters::change_folder(mailbox, &parsed, allowed),
        "filtros" => filters::list(mailbox, &parsed),
        "filtro" => filters::change(mailbox, &parsed, allowed),
        "listar" => list(mailbox, &parsed),
        "buscar" => search(mailbox, &parsed),
        "ler" => read(mailbox, &parsed),
        "mover" => move_to(mailbox, &parsed, allowed),
        "arquivar" => act(mailbox, &parsed.words, &Act::Archive, allowed),
        "apagar" => act(mailbox, &parsed.words, &Act::Trash, allowed),
        "marcar" => mark(mailbox, &parsed),
        "rascunho" => {
            draft(mailbox, &parsed).map(|d| compose(d, "Rascunho aberto no PMail para você conferir e enviar."))
        }
        "enviar" => send(mailbox, &parsed, allowed),
        "agenda" => agenda(mailbox, &parsed),
        "admin" => return admin::run(rest, organizations, allowed.admin),
        other => Err(format!("comando desconhecido: {other}. Veja pmail ajuda.")),
    };
    result.unwrap_or_else(|error| Reply {
        text: format!("erro: {error}"),
        ok: false,
        ..Reply::default()
    })
}

/// A command's words and options: `--name value` pairs (a bare `--flag` is "true") and the rest, in order.
#[derive(Debug, Default)]
struct Args {
    words: Vec<String>,
    options: Vec<(String, String)>,
}

impl Args {
    /// Options that take no value.
    const FLAGS: [&str; 4] = [
        "--nao-lidas",
        "--manter-na-entrada",
        "--descartar-regras-do-outlook",
        alerts::ONCE,
    ];

    fn parse(args: &[String]) -> Self {
        let mut parsed = Self::default();
        let mut rest = args.iter();
        while let Some(arg) = rest.next() {
            if Self::FLAGS.contains(&arg.as_str()) {
                parsed.options.push((arg.clone(), "true".into()));
            } else if arg.starts_with("--") || arg == "-n" {
                parsed
                    .options
                    .push((arg.clone(), rest.next().cloned().unwrap_or_default()));
            } else {
                parsed.words.push(arg.clone());
            }
        }
        parsed
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.options
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// Every value given to `name`, in order.
    fn all(&self, name: &str) -> Vec<String> {
        self.options
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.trim().to_owned())
            .collect()
    }

    /// Refuses an option outside `known` or with nothing after it: a mistyped one, left out in silence, would do more
    /// than was asked.
    fn only(&self, known: &[&str]) -> Result<(), String> {
        for (name, value) in &self.options {
            if !known.contains(&name.as_str()) {
                return Err(format!("opção desconhecida: {name}. Veja pmail ajuda."));
            }
            if value.trim().is_empty() || value.starts_with("--") {
                return Err(format!("{name} pede um valor"));
            }
        }
        Ok(())
    }

    fn number(&self, name: &str, default: usize) -> Result<usize, String> {
        self.get(name)
            .map_or(Ok(default), |v| v.parse().map_err(|_| format!("{name} pede um número")))
    }
}

fn text(words: &str) -> Reply {
    Reply {
        text: words.to_owned(),
        ok: true,
        ..Reply::default()
    }
}

fn done(words: String, kind: Done, count: usize) -> Reply {
    Reply {
        text: words,
        ok: true,
        done: Some((kind, count)),
        ..Reply::default()
    }
}

fn compose(draft: Draft, words: &str) -> Reply {
    Reply {
        text: words.to_owned(),
        ok: true,
        compose: Some(draft),
        done: Some((Done::Drafted, 1)),
    }
}

fn folders(mailbox: &dyn Mailbox) -> Result<Reply, String> {
    let lines: Vec<String> = mailbox
        .folders()?
        .into_iter()
        .map(|f| {
            let indent = "  ".repeat(f.depth as usize);
            let kind = if f.account { " (conta)" } else { "" };
            format!("{}\t{indent}{}{kind}\t{}\t{}", f.id, f.name, f.unread, f.total)
        })
        .collect();
    Ok(text(&format!("id\tpasta\tnão lidas\ttotal\n{}", lines.join("\n"))))
}

/// The account named `name`, in any case.
fn account(mailbox: &dyn Mailbox, name: &str) -> Result<String, String> {
    if name.trim().is_empty() {
        return Err("diga a conta (pmail contas)".into());
    }
    mailbox
        .accounts()
        .into_iter()
        .find(|a| a.eq_ignore_ascii_case(name))
        .ok_or_else(|| format!("conta não encontrada: {name}. Veja pmail contas."))
}

/// The place `name` points at: a list of the sidebar, an account or one of the account's folders.
fn place(mailbox: &dyn Mailbox, name: &str) -> Result<Place, String> {
    let fixed = match name.to_lowercase().as_str() {
        "" | "entrada" | "caixa de entrada" => Some(Place::Inbox),
        "sinalizados" | "sinalizadas" => Some(Place::Flagged),
        "enviados" | "enviadas" => Some(Place::Sent),
        "arquivo" | "arquivados" => Some(Place::Archive),
        "lixeira" => Some(Place::Trash),
        _ => None,
    };
    if let Some(place) = fixed {
        return Ok(place);
    }
    let folder = folder(mailbox, name)?;
    Ok(if folder.account {
        Place::Account(folder.name)
    } else {
        Place::Folder(folder.id)
    })
}

/// The folder (or account heading) whose id or name is `name`, the name in any case.
fn folder(mailbox: &dyn Mailbox, name: &str) -> Result<Folder, String> {
    let all = mailbox.folders()?;
    if let Some(found) = all.iter().find(|f| f.id == name) {
        return Ok(found.clone());
    }
    let named: Vec<&Folder> = all.iter().filter(|f| f.name.eq_ignore_ascii_case(name)).collect();
    match named.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(format!("pasta não encontrada: {name}. Veja pmail pastas.")),
        _ => Err(format!("há mais de uma pasta {name}: use o id (pmail pastas).")),
    }
}

/// One message's line: id, when, marks, sender and subject.
fn line(m: &Message) -> String {
    let when = DateTime::from_timestamp(m.received, 0).map_or_else(
        || format!("{} {}", m.date, m.time),
        |at| at.with_timezone(&Local).format("%d/%m/%Y %H:%M").to_string(),
    );
    let marks = match (m.unread, m.flagged) {
        (true, true) => "ns",
        (true, false) => "n",
        (false, true) => "s",
        (false, false) => "-",
    };
    let from = if m.from.address.is_empty() || m.from.name == m.from.address {
        m.from.name.clone()
    } else {
        format!("{} <{}>", m.from.name, m.from.address)
    };
    format!("{}\t{when}\t{marks}\t{from}\t{}", m.id, m.subject)
}

fn lines(messages: &[Message], more: bool) -> String {
    if messages.is_empty() {
        return "nenhuma mensagem".into();
    }
    let mut out: Vec<String> = messages.iter().map(line).collect();
    if more {
        out.push("… há mais; aumente -n".into());
    }
    out.join("\n")
}

fn list(mailbox: &dyn Mailbox, args: &Args) -> Result<Reply, String> {
    let shown = args.number("-n", SHOWN)?;
    let place = place(mailbox, &args.words.join(" "))?;
    let listing = mailbox.list(&place, u32::try_from(shown.saturating_add(1)).unwrap_or(u32::MAX))?;
    let unread_only = args.get("--nao-lidas").is_some();
    let messages: Vec<Message> = listing
        .messages
        .into_iter()
        .filter(|m| place.shows(m) && (!unread_only || m.unread))
        .collect();
    let more = listing.more || messages.len() > shown;
    let shown_messages = &messages[..messages.len().min(shown)];
    Ok(done(lines(shown_messages, more), Done::Searched, 1))
}

fn search(mailbox: &dyn Mailbox, args: &Args) -> Result<Reply, String> {
    let words = args.words.join(" ");
    if words.trim().is_empty() {
        return Err("diga o que buscar: pmail buscar <palavras>".into());
    }
    let shown = args.number("-n", SHOWN)?;
    let limit = u32::try_from(shown.saturating_add(1)).unwrap_or(u32::MAX);
    // A mailbox without a search index (the sample) is searched by reading its inbox.
    let messages = if let Some(listing) = mailbox.search(&words, limit)? {
        listing.messages
    } else {
        let wanted: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
        mailbox
            .list(&Place::Inbox, u32::MAX)?
            .messages
            .into_iter()
            .filter(|m| {
                let seen = format!(
                    "{} {} {} {} {}",
                    m.from.name, m.from.address, m.subject, m.preview, m.body
                )
                .to_lowercase();
                wanted.iter().all(|w| seen.contains(w))
            })
            .collect()
    };
    let more = messages.len() > shown;
    let found = &messages[..messages.len().min(shown)];
    Ok(done(lines(found, more), Done::Searched, 1))
}

fn read(mailbox: &dyn Mailbox, args: &Args) -> Result<Reply, String> {
    let [id] = args.words.as_slice() else {
        return Err("diga uma mensagem: pmail ler <id>".into());
    };
    let max = args.number("--max", READ_CHARS)?;
    let m = mailbox.message(id)?;
    let body = crate::text::readable(&mailbox.body(id)?);
    let cut: String = body.chars().take(max).collect();
    let rest = body.chars().count().saturating_sub(max);
    let mut out = vec![
        line(&m),
        format!("De: {} <{}>", m.from.name, m.from.address),
        format!("Conta: {}", m.account),
        format!("Assunto: {}", m.subject),
    ];
    if !m.reply_to.is_empty() {
        out.push(format!("Responder a: {}", m.reply_to));
    }
    if let Some(file) = &m.attachment {
        out.push(format!("Anexo: {} ({})", file.name, file.size));
    }
    out.push(String::new());
    out.push(cut);
    if rest > 0 {
        out.push(format!("… mais {rest} caracteres; use --max"));
    }
    Ok(done(out.join("\n"), Done::Read, 1))
}

fn move_to(mailbox: &dyn Mailbox, args: &Args, allowed: Allowed) -> Result<Reply, String> {
    let to = args
        .get("--para")
        .ok_or("diga para onde: pmail mover <id>... --para <pasta>")?;
    let how = match place(mailbox, to)? {
        Place::Inbox => Act::ToInbox,
        Place::Archive => Act::Archive,
        Place::Trash => Act::Trash,
        Place::Sent => Act::ToSent,
        Place::Folder(id) => Act::Move(id),
        _ => return Err(format!("não dá para mover para {to}")),
    };
    act(mailbox, &args.words, &how, allowed)
}

/// Whether the settings let an agent move mail, by hand or with a filter.
fn may_move(allowed: Allowed) -> Result<(), String> {
    if allowed.move_delete {
        Ok(())
    } else {
        Err("os Ajustes do PMail não deixam agentes mover nem apagar (Ajustes › Agentes)".into())
    }
}

fn act(mailbox: &dyn Mailbox, ids: &[String], how: &Act, allowed: Allowed) -> Result<Reply, String> {
    may_move(allowed)?;
    if ids.is_empty() {
        return Err("diga quais mensagens (ids)".into());
    }
    mailbox.act(how, ids)?;
    let words = match how {
        Act::Archive => "arquivada(s)",
        Act::Trash => "na lixeira",
        Act::ToInbox => "de volta à entrada",
        _ => "movida(s)",
    };
    Ok(done(
        format!("{} mensagem(ns) {words}", ids.len()),
        Done::Moved,
        ids.len(),
    ))
}

fn mark(mailbox: &dyn Mailbox, args: &Args) -> Result<Reply, String> {
    let Some((how, ids)) = args.words.split_last() else {
        return Err("pmail marcar <id>... lida|nao-lida|sinalizada|sem-sinal".into());
    };
    let act = match how.as_str() {
        "lida" | "lidas" => Act::Read,
        "nao-lida" | "nao-lidas" | "não-lida" => Act::Unread,
        "sinalizada" | "sinalizadas" => Act::Flag,
        "sem-sinal" => Act::Unflag,
        other => {
            return Err(format!(
                "marca desconhecida: {other} (lida, nao-lida, sinalizada, sem-sinal)"
            ));
        }
    };
    if ids.is_empty() {
        return Err("diga quais mensagens (ids)".into());
    }
    mailbox.act(&act, ids)?;
    Ok(done(
        format!("{} mensagem(ns) marcada(s)", ids.len()),
        Done::Marked,
        ids.len(),
    ))
}

/// The message the options describe: new, or answering or forwarding the message an option names.
fn draft(mailbox: &dyn Mailbox, args: &Args) -> Result<Draft, String> {
    let answering = [
        ("--responder", Respond::Reply),
        ("--responder-todos", Respond::ReplyAll),
        ("--encaminhar", Respond::Forward),
    ]
    .into_iter()
    .find_map(|(name, how)| args.get(name).map(|id| (id, how)));
    let mut draft = match answering {
        Some((id, how)) => {
            let message = mailbox.message(id)?;
            let mut draft = Draft::answering(&message, how, mailbox.live());
            // The window's compose sheet starts on this identity: the account the message came to.
            if let Some(identity) = mailbox.identities().into_iter().find(|i| i.account == message.account) {
                draft.from = identity.id;
            }
            draft
        }
        None => Draft::default(),
    };
    if let Some(to) = args.get("--para") {
        to.clone_into(&mut draft.to);
    }
    if let Some(cc) = args.get("--cc") {
        cc.clone_into(&mut draft.cc);
    }
    if let Some(subject) = args.get("--assunto") {
        subject.clone_into(&mut draft.subject);
    }
    if let Some(from) = args.get("--de") {
        let identity = mailbox
            .identities()
            .into_iter()
            .find(|i| i.account.eq_ignore_ascii_case(from) || i.line.to_lowercase().contains(&from.to_lowercase()))
            .ok_or_else(|| format!("conta não encontrada: {from}. Veja pmail contas."))?;
        draft.from = identity.id;
    }
    let typed = args.get("--texto").unwrap_or_default();
    // What is typed goes above what the draft already holds (a forwarded message in the sample).
    draft.body = format!("{typed}{}", draft.body);
    Ok(draft)
}

fn send(mailbox: &dyn Mailbox, args: &Args, allowed: Allowed) -> Result<Reply, String> {
    let draft = draft(mailbox, args)?;
    if !allowed.send {
        return Ok(compose(
            draft,
            "Os Ajustes não deixam agentes enviar: a mensagem foi aberta no PMail como rascunho para você conferir.",
        ));
    }
    if draft.to.trim().is_empty() {
        return Err("a mensagem não tem destinatário (--para)".into());
    }
    mailbox.send(&draft)?;
    Ok(done(format!("enviada para {}", draft.to), Done::Sent, 1))
}

fn agenda(mailbox: &dyn Mailbox, args: &Args) -> Result<Reply, String> {
    let day = match args.words.first() {
        Some(day) => {
            NaiveDate::parse_from_str(day, "%Y-%m-%d").map_err(|_| format!("data inválida: {day} (AAAA-MM-DD)"))?
        }
        None => Local::now().date_naive(),
    };
    let days = i64::try_from(args.number("--dias", 7)?).unwrap_or(7);
    let from = day.and_time(NaiveTime::MIN);
    let events = mailbox.events(from, from + Duration::days(days))?;
    if events.is_empty() {
        return Ok(text("nenhum compromisso"));
    }
    let mut out = vec!["id\tinício\tfim\ttítulo\tlocal".to_owned()];
    out.extend(events.iter().map(|e| {
        let (start, end) = if e.all_day {
            (e.start.format("%d/%m/%Y").to_string(), "dia todo".to_owned())
        } else {
            (
                e.start.format("%d/%m/%Y %H:%M").to_string(),
                e.end.format("%H:%M").to_string(),
            )
        };
        format!("{}\t{start}\t{end}\t{}\t{}", e.id, e.title, e.location)
    }));
    Ok(text(&out.join("\n")))
}
