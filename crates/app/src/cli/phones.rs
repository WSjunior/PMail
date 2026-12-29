//! `pmail contatos`: the numbers a contact has more than once, shown before anything changes and taken out by contact.

use std::fmt::Write as _;

use pmail_core::phone::{key, tail};

use super::{Allowed, Args, Done, Reply, done, may_move, text};
use crate::source::{ContactPhones, Mailbox, Phone, Repeat};

pub fn run(mailbox: &dyn Mailbox, args: &Args, allowed: Allowed) -> Result<Reply, String> {
    args.only(&[])?;
    match args.words.split_first() {
        Some((verb, account)) if verb == "duplicados" => {
            let account = super::account(mailbox, &account.join(" "))?;
            Ok(text(&preview(&mailbox.contact_phones(&account)?)))
        }
        Some((verb, ids)) if verb == "limpar" && !ids.is_empty() => {
            may_move(allowed)?;
            Ok(clean(mailbox, ids))
        }
        _ => Err("pmail contatos duplicados <conta>, ou pmail contatos limpar <id>...".into()),
    }
}

fn preview(contacts: &[ContactPhones]) -> String {
    let mut out = "id\tcontato\tfica\tsai".to_owned();
    let mut repeated = 0;
    for contact in contacts.iter().filter(|c| !c.repeats.is_empty()) {
        repeated += 1;
        for repeat in &contact.repeats {
            let _ = write!(out, "\n{}\t{}\t{}", contact.id, contact.name, said(repeat));
        }
    }
    let look = to_look_at(contacts);
    if !look.is_empty() {
        let _ = write!(out, "\n\npara conferir (o limpar não mexe):\n{}", look.join("\n"));
    }
    let numbers: usize = contacts.iter().map(|c| c.phones.len()).sum();
    let _ = write!(
        out,
        "\n\n{} contato(s), {numbers} telefone(s): {repeated} contato(s) com telefone repetido",
        contacts.len()
    );
    out
}

/// What may be repeated and only a person can tell: numbers of one contact that differ in the area or in the ninth
/// digit, and one number in two contacts.
fn to_look_at(contacts: &[ContactPhones]) -> Vec<String> {
    let mut lines = Vec::new();
    for contact in contacts {
        for (at, a) in contact.phones.iter().enumerate() {
            for b in &contact.phones[at + 1..] {
                if key(&a.number) != key(&b.number) && tail(&a.number).is_some_and(|t| tail(&b.number) == Some(t)) {
                    lines.push(format!("parecidos em {}: {} e {}", contact.name, phone(a), phone(b)));
                }
            }
        }
    }
    let mut owners: Vec<(String, &Phone, Vec<&ContactPhones>)> = Vec::new();
    for contact in contacts {
        for number in &contact.phones {
            let Some(key) = key(&number.number) else {
                continue;
            };
            match owners.iter_mut().find(|(k, ..)| *k == key) {
                Some((_, _, who)) if who.iter().all(|c| c.id != contact.id) => who.push(contact),
                Some(_) => {}
                None => owners.push((key, number, vec![contact])),
            }
        }
    }
    lines.extend(owners.iter().filter(|(.., who)| who.len() > 1).map(|(_, number, who)| {
        let names: Vec<&str> = who.iter().map(|c| c.name.as_str()).collect();
        format!("{} em {} contatos: {}", number.number, who.len(), names.join(" | "))
    }));
    lines
}

fn clean(mailbox: &dyn Mailbox, ids: &[String]) -> Reply {
    let mut lines = Vec::new();
    for (cleaned, id) in ids.iter().enumerate() {
        match mailbox.clean_phones(id) {
            Ok(gone) => lines.extend(gone.iter().map(|repeat| format!("{id}\t{}", said(repeat)))),
            Err(why) => {
                // What already went is said too: it is what undoing by hand would need.
                lines.push(format!("erro: {id}: {why} ({cleaned} de {} limpo(s))", ids.len()));
                return Reply {
                    ok: false,
                    ..done(lines.join("\n"), Done::Organized, cleaned)
                };
            }
        }
    }
    lines.push(format!("{} contato(s) limpo(s) e conferido(s)", ids.len()));
    done(lines.join("\n"), Done::Organized, ids.len())
}

fn said(repeat: &Repeat) -> String {
    let gone: Vec<String> = repeat.gone.iter().map(phone).collect();
    format!("{}\t{}", phone(&repeat.kept), gone.join(", "))
}

fn phone(phone: &Phone) -> String {
    format!("{} ({})", phone.number, label(&phone.label))
}

/// Exchange's label as Outlook says it in Portuguese; one it does not have stays as it came.
fn label(name: &str) -> &str {
    match name {
        "MobilePhone" => "celular",
        "BusinessPhone" => "comercial",
        "BusinessPhone2" => "comercial 2",
        "HomePhone" => "residencial",
        "HomePhone2" => "residencial 2",
        "CompanyMainPhone" => "principal da empresa",
        "CarPhone" => "carro",
        "OtherTelephone" => "outro",
        "PrimaryPhone" => "principal",
        "Callback" => "retorno de chamada",
        "RadioPhone" => "rádio",
        "Isdn" => "ISDN",
        "AssistantPhone" => "assistente",
        "BusinessFax" => "fax comercial",
        "HomeFax" => "fax residencial",
        "OtherFax" => "outro fax",
        "Pager" => "pager",
        "Telex" => "telex",
        "TtyTddPhone" => "TTY/TDD",
        other => other,
    }
}
