//! `pmail admin`: the Exchange organization and its directory, for an agent, when Ajustes › Agentes lets agents
//! administer. Lines are tab-separated, as the mail commands'. A password is never taken on the command line: a
//! reset makes one and answers it.

use std::fmt::Write as _;

use crate::organization::{Group, Mailbox, NewGroup, Organization, Organizations, Reset, Restriction, User};

use super::{Done, Reply, done, text};

/// The commands, for `pmail admin ajuda`.
pub const HELP: &str = "\
pmail admin: o Exchange e o AD da organização da conta (o PMail aberto executa).

  pmail admin organizacoes             contas com a administração configurada
  pmail admin grupos [busca]           grupos de distribuição: id, endereço, nome, tipo
  pmail admin membros <grupo>          membros de um grupo (id, nome, alias ou endereço)
  pmail admin criar-grupo <nome> [--endereco A] [--alias X] [--ou OU] [--donos a,b]
                 [--membros a,b] [--seguranca] [--entrada aberta|fechada|aprovacao]
                 [--externos] [--oculto]
                                       cria um grupo (por padrão só recebe da organização)
  pmail admin adicionar-membro <grupo> <membro>...
  pmail admin remover-membro <grupo> <membro>...
  pmail admin caixas [busca]           caixas de correio: id, endereço, nome, tipo
  pmail admin caixa <caixa>            detalhes, uso e permissões de uma caixa
  pmail admin contatos [busca]         contatos de email: id, endereço externo, nome
  pmail admin usuarios <busca>         usuários do AD: conta, nome, email, estado
  pmail admin usuario <conta>          detalhes e grupos de um usuário
  pmail admin resetar-senha <conta> [--trocar] [--desbloquear]
                                       gera uma senha nova e a mostra
  pmail admin desbloquear <conta>

Com mais de uma organização, --conta <nome ou id> escolhe a conta.";

/// Options that take no value.
const FLAGS: [&str; 5] = ["--seguranca", "--externos", "--oculto", "--trocar", "--desbloquear"];

#[derive(Debug, Default)]
struct Args {
    words: Vec<String>,
    options: Vec<(String, String)>,
}

impl Args {
    fn parse(args: &[String]) -> Self {
        let mut parsed = Self::default();
        let mut rest = args.iter();
        while let Some(arg) = rest.next() {
            if FLAGS.contains(&arg.as_str()) {
                parsed.options.push((arg.clone(), "true".into()));
            } else if arg.starts_with("--") {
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

    fn flag(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    fn list(&self, name: &str) -> Vec<String> {
        self.get(name)
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect()
    }

    fn first(&self, what: &str) -> Result<&str, String> {
        self.words
            .first()
            .map(String::as_str)
            .ok_or_else(|| format!("falta {what}"))
    }
}

/// Runs `pmail admin <args>` on the organizations.
#[must_use]
pub fn run(args: &[String], organizations: &dyn Organizations, allowed: bool) -> Reply {
    let Some((command, rest)) = args.split_first() else {
        return text(HELP);
    };
    if matches!(command.as_str(), "ajuda" | "--help" | "-h" | "help") {
        return text(HELP);
    }
    if !allowed {
        return refused(
            "os Ajustes não deixam agentes administrarem o Exchange: ligue em Ajustes › Agentes › Permissões",
        );
    }
    let parsed = Args::parse(rest);
    if command == "organizacoes" {
        let lines: Vec<String> = organizations
            .administered()
            .iter()
            .map(|(id, name)| format!("{id}\t{name}"))
            .collect();
        return text(&lines.join("\n"));
    }
    let organization = match pick(organizations, parsed.get("--conta")) {
        Ok(organization) => organization,
        Err(error) => return refused(&error),
    };
    let org = &*organization;
    let result = match command.as_str() {
        "grupos" => groups(org, &parsed),
        "membros" => members(org, &parsed),
        "criar-grupo" => create_group(org, &parsed),
        "adicionar-membro" => membership(org, &parsed, true),
        "remover-membro" => membership(org, &parsed, false),
        "caixas" => mailboxes(org, &parsed),
        "caixa" => mailbox(org, &parsed),
        "contatos" => contacts(org, &parsed),
        "usuarios" => users(org, &parsed),
        "usuario" => user(org, &parsed),
        "resetar-senha" => reset(org, &parsed),
        "desbloquear" => unlock(org, &parsed),
        other => Err(format!("comando desconhecido: admin {other}. Veja pmail admin ajuda.")),
    };
    result.unwrap_or_else(|error| refused(&error))
}

fn refused(error: &str) -> Reply {
    Reply {
        text: format!("erro: {error}"),
        ok: false,
        ..Reply::default()
    }
}

/// The organization of the account named or numbered `account`, or the only one.
fn pick(organizations: &dyn Organizations, account: Option<&str>) -> Result<std::sync::Arc<dyn Organization>, String> {
    let administered = organizations.administered();
    let chosen = match account {
        Some(wanted) => administered
            .iter()
            .find(|(id, name)| id.to_string() == wanted || name.eq_ignore_ascii_case(wanted))
            .ok_or_else(|| format!("nenhuma conta administrada chamada {wanted}"))?,
        None => administered.first().ok_or(
            "nenhuma conta tem a administração configurada: configure em Ajustes › conta do Exchange › Administração",
        )?,
    };
    organizations.organization(chosen.0)
}

fn admin_done(words: String) -> Reply {
    done(words, Done::Administered, 1)
}

fn matches(query: &str, fields: &[&str]) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty() || fields.iter().any(|f| f.to_lowercase().contains(&query))
}

fn group_line(g: &Group) -> String {
    let kind = if g.security { "segurança" } else { "distribuição" };
    let hidden = if g.hidden { "\toculto" } else { "" };
    format!("{}\t{}\t{}\t{kind}{hidden}", g.id, g.address, g.display_name)
}

/// The group a word names: its id, name, display name, alias or address.
fn find_group(org: &dyn Organization, wanted: &str) -> Result<Group, String> {
    let groups = org.groups()?;
    let same = |g: &&Group| {
        g.id == wanted
            || [&g.name, &g.display_name, &g.alias, &g.address]
                .iter()
                .any(|f| f.eq_ignore_ascii_case(wanted))
    };
    groups
        .iter()
        .find(same)
        .cloned()
        .ok_or_else(|| format!("nenhum grupo {wanted}; veja pmail admin grupos"))
}

fn groups(org: &dyn Organization, args: &Args) -> Result<Reply, String> {
    let query = args.words.join(" ");
    let lines: Vec<String> = org
        .groups()?
        .iter()
        .filter(|g| matches(&query, &[&g.display_name, &g.alias, &g.address]))
        .map(group_line)
        .collect();
    Ok(admin_done(lines.join("\n")))
}

fn members(org: &dyn Organization, args: &Args) -> Result<Reply, String> {
    let group = find_group(org, args.first("o grupo")?)?;
    let lines: Vec<String> = org
        .members(&group.id)?
        .iter()
        .map(|m| format!("{}\t{}\t{}\t{}", m.id, m.address, m.display_name, m.kind))
        .collect();
    Ok(admin_done(lines.join("\n")))
}

fn create_group(org: &dyn Organization, args: &Args) -> Result<Reply, String> {
    let name = args.words.join(" ");
    if name.trim().is_empty() {
        return Err("falta o nome do grupo".into());
    }
    let join = match args.get("--entrada").unwrap_or("fechada") {
        "aberta" => Restriction::Open,
        "aprovacao" => Restriction::ApprovalRequired,
        "fechada" => Restriction::Closed,
        other => return Err(format!("--entrada aceita aberta, fechada ou aprovacao, não {other}")),
    };
    let new = NewGroup {
        name: name.clone(),
        display_name: name,
        alias: args.get("--alias").unwrap_or_default().to_owned(),
        address: args.get("--endereco").unwrap_or_default().to_owned(),
        security: args.flag("--seguranca"),
        unit: args.get("--ou").unwrap_or_default().to_owned(),
        owners: args.list("--donos"),
        members: args.list("--membros"),
        join,
        depart: join,
        internal_only: !args.flag("--externos"),
        hidden: args.flag("--oculto"),
    };
    let made = org.create_group(&new)?;
    Ok(admin_done(format!("criado\n{}", group_line(&made))))
}

fn membership(org: &dyn Organization, args: &Args, join: bool) -> Result<Reply, String> {
    let group = find_group(org, args.first("o grupo")?)?;
    let who = &args.words[1..];
    if who.is_empty() {
        return Err("falta o membro".into());
    }
    // Who leaves is named as the person says it; the group's members are read once to find them.
    let current = if join { Vec::new() } else { org.members(&group.id)? };
    let mut out = Vec::new();
    let mut failed = false;
    for member in who {
        let id = current
            .iter()
            .find(|m| {
                m.id == *member
                    || [&m.name, &m.display_name, &m.address]
                        .iter()
                        .any(|f| f.eq_ignore_ascii_case(member))
            })
            .map_or_else(|| member.clone(), |m| m.id.clone());
        let done = if join {
            org.add_member(&group.id, &id)
        } else {
            org.remove_member(&group.id, &id)
        };
        out.push(match done {
            Ok(()) => format!("{member}\t{}", if join { "adicionado" } else { "removido" }),
            Err(error) => {
                failed = true;
                format!("{member}\terro: {error}")
            }
        });
    }
    let mut reply = admin_done(out.join("\n"));
    // One that failed fails the command, so an agent does not take it as done.
    reply.ok = !failed;
    Ok(reply)
}

fn mailbox_line(m: &Mailbox) -> String {
    let hidden = if m.hidden { "\toculta" } else { "" };
    format!(
        "{}\t{}\t{}\t{}{hidden}",
        m.id,
        m.address,
        m.display_name,
        m.kind.label()
    )
}

fn mailboxes(org: &dyn Organization, args: &Args) -> Result<Reply, String> {
    let query = args.words.join(" ");
    let lines: Vec<String> = org
        .mailboxes()?
        .iter()
        .filter(|m| matches(&query, &[&m.display_name, &m.alias, &m.address, &m.account]))
        .map(mailbox_line)
        .collect();
    Ok(admin_done(lines.join("\n")))
}

fn mailbox(org: &dyn Organization, args: &Args) -> Result<Reply, String> {
    let wanted = args.first("a caixa")?;
    let all = org.mailboxes()?;
    let found = all
        .iter()
        .find(|m| {
            m.id == wanted
                || [&m.name, &m.display_name, &m.alias, &m.address, &m.account]
                    .iter()
                    .any(|f| f.eq_ignore_ascii_case(wanted))
        })
        .ok_or_else(|| format!("nenhuma caixa {wanted}; veja pmail admin caixas"))?;
    let usage = org.usage(&found.id)?;
    let access = org.access(found)?;
    let mut out = String::new();
    let _ = writeln!(out, "Nome: {}", found.display_name);
    let _ = writeln!(out, "Endereço: {}", found.address);
    let _ = writeln!(out, "Tipo: {}", found.kind.label());
    let _ = writeln!(out, "Conta: {}", found.account);
    let _ = writeln!(
        out,
        "Oculta da lista de endereços: {}",
        if found.hidden { "sim" } else { "não" }
    );
    let others = pmail_admin::exchange::other_addresses(found);
    if !others.is_empty() {
        let _ = writeln!(out, "Outros endereços: {}", others.join(", "));
    }
    if !found.forward_to.is_empty() || !found.forward_smtp.is_empty() {
        let target = if found.forward_to.is_empty() {
            &found.forward_smtp
        } else {
            &found.forward_to
        };
        let keep = if found.keep_forwarded {
            " (mantém uma cópia)"
        } else {
            ""
        };
        let _ = writeln!(out, "Encaminha para: {target}{keep}");
    }
    if let Some(bytes) = usage.bytes {
        let _ = writeln!(out, "Tamanho: {}", pmail_core::mail::size(bytes));
    }
    if let Some(items) = usage.items {
        let _ = writeln!(out, "Itens: {items}");
    }
    let _ = writeln!(out, "Acesso total: {}", none_or(&access.full));
    let _ = writeln!(out, "Enviar como: {}", none_or(&access.send_as));
    let _ = write!(out, "Enviar em nome de: {}", none_or(&access.on_behalf));
    Ok(admin_done(out))
}

fn none_or(list: &[String]) -> String {
    if list.is_empty() {
        "ninguém".to_owned()
    } else {
        list.join(", ")
    }
}

fn contacts(org: &dyn Organization, args: &Args) -> Result<Reply, String> {
    let query = args.words.join(" ");
    let lines: Vec<String> = org
        .contacts()?
        .iter()
        .filter(|c| matches(&query, &[&c.display_name, &c.external, &c.alias]))
        .map(|c| format!("{}\t{}\t{}", c.id, c.external, c.display_name))
        .collect();
    Ok(admin_done(lines.join("\n")))
}

fn state(user: &User) -> String {
    let mut marks = vec![if user.enabled { "ativo" } else { "desativado" }];
    if user.locked {
        marks.push("bloqueado");
    }
    if user.must_change {
        marks.push("troca a senha no próximo logon");
    }
    marks.join(", ")
}

fn users(org: &dyn Organization, args: &Args) -> Result<Reply, String> {
    let query = args.words.join(" ");
    if query.trim().is_empty() {
        return Err("diga o que buscar: parte do nome, da conta ou do email".into());
    }
    let lines: Vec<String> = org
        .users(&query)?
        .iter()
        .map(|u| format!("{}\t{}\t{}\t{}", u.account, u.display_name, u.mail, state(u)))
        .collect();
    Ok(admin_done(lines.join("\n")))
}

/// The user whose logon name is `account`.
fn find_user(org: &dyn Organization, account: &str) -> Result<User, String> {
    org.users(account)?
        .into_iter()
        .find(|u| u.account.eq_ignore_ascii_case(account))
        .ok_or_else(|| format!("nenhum usuário com a conta {account}; veja pmail admin usuarios"))
}

fn user(org: &dyn Organization, args: &Args) -> Result<Reply, String> {
    let found = find_user(org, args.first("a conta")?)?;
    let mut out = String::new();
    let _ = writeln!(out, "Nome: {}", found.display_name);
    let _ = writeln!(out, "Conta: {}", found.account);
    let _ = writeln!(out, "Logon: {}", found.user_principal);
    let _ = writeln!(out, "Email: {}", found.mail);
    let _ = writeln!(out, "Estado: {}", state(&found));
    for (label, value) in [
        ("Cargo", &found.title),
        ("Departamento", &found.department),
        ("Telefone", &found.phone),
        ("Celular", &found.mobile),
    ] {
        if !value.is_empty() {
            let _ = writeln!(out, "{label}: {value}");
        }
    }
    if let Some(at) = found.last_logon {
        let _ = writeln!(out, "Último logon: {}", at.format("%d/%m/%Y %H:%M"));
    }
    let groups: Vec<String> = found
        .groups
        .iter()
        .map(|g| pmail_admin::directory::rdn_name(g))
        .collect();
    let _ = write!(out, "Grupos: {}", none_or(&groups));
    Ok(admin_done(out))
}

fn reset(org: &dyn Organization, args: &Args) -> Result<Reply, String> {
    let found = find_user(org, args.first("a conta")?)?;
    let password = org.reset_password(
        &found.dn,
        &Reset {
            password: String::new(),
            must_change: args.flag("--trocar"),
            unlock: args.flag("--desbloquear"),
        },
    )?;
    Ok(admin_done(format!("senha nova de {}: {password}", found.account)))
}

fn unlock(org: &dyn Organization, args: &Args) -> Result<Reply, String> {
    let found = find_user(org, args.first("a conta")?)?;
    org.unlock(&found.dn)?;
    Ok(admin_done(format!("{} desbloqueado", found.account)))
}
