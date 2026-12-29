//! The `pmail` commands an agent runs, over the sample mailbox: what each one answers and what it changes.

mod common;

use chrono::NaiveDate;
use pmail_app::cli::{self, Allowed, Launch, SignIn};
use pmail_app::organization::{SAMPLE_PASSWORD, SampleOrganization, SampleOrganizations};
use pmail_app::source::{
    AccountServer, Accounts as _, ContactPhones, Identity, Mailbox, NewAccount, Phone, Place, Repeat, Respond, Sample,
};

fn sample() -> Sample {
    Sample::new(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap())
}

const ALL: Allowed = Allowed {
    send: true,
    move_delete: true,
    admin: true,
};

const CAUTIOUS: Allowed = Allowed {
    send: false,
    move_delete: false,
    admin: false,
};

fn run(mailbox: &Sample, line: &str, allowed: Allowed) -> cli::Reply {
    let args: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
    cli::run(
        &args,
        mailbox,
        &pmail_app::organization::SampleOrganizations::none(),
        allowed,
    )
}

fn ids(mailbox: &Sample, place: &Place) -> Vec<String> {
    mailbox
        .list(place, 100)
        .unwrap()
        .messages
        .into_iter()
        .map(|m| m.id)
        .collect()
}

#[test]
fn listing_shows_each_inbox_message_on_one_line_with_its_id() {
    let reply = run(&sample(), "listar", ALL);

    assert!(reply.ok);
    let line = reply.text.lines().find(|l| l.starts_with("1\t")).unwrap_or_default();
    assert!(
        line.contains("Marina Costa") && line.contains("Proposta revisada do contrato"),
        "{}",
        reply.text
    );
}

#[test]
fn searching_finds_messages_by_their_words() {
    let reply = run(&sample(), "buscar fatura", ALL);

    assert!(reply.text.lines().any(|l| l.starts_with("4\t")), "{}", reply.text);
}

#[test]
fn searching_leaves_out_what_does_not_match() {
    let reply = run(&sample(), "buscar fatura", ALL);

    assert!(!reply.text.lines().any(|l| l.starts_with("1\t")), "{}", reply.text);
}

#[test]
fn reading_shows_the_sender_the_subject_and_the_text() {
    let reply = run(&sample(), "ler 1", ALL);

    assert!(
        reply.text.contains("marina@estudiocosta.com.br") && reply.text.contains("Proposta revisada do contrato"),
        "{}",
        reply.text
    );
}

#[test]
fn reading_a_message_that_is_not_there_fails() {
    let reply = run(&sample(), "ler 999", ALL);

    assert!(!reply.ok);
}

#[test]
fn moving_puts_the_messages_in_the_folder_named() {
    let mailbox = sample();
    let folder = mailbox.folder_new(None, "Assinaturas").unwrap();

    run(&mailbox, "mover 1 2 --para assinaturas", ALL);

    assert_eq!(ids(&mailbox, &Place::Folder(folder)), ["1", "2"]);
}

#[test]
fn moving_is_refused_when_the_settings_do_not_allow_it() {
    let mailbox = sample();
    mailbox.folder_new(None, "Assinaturas").unwrap();

    let reply = run(&mailbox, "mover 1 --para Assinaturas", CAUTIOUS);

    assert!(!reply.ok && ids(&mailbox, &Place::Inbox).contains(&"1".to_owned()));
}

#[test]
fn deleting_moves_to_the_trash() {
    let mailbox = sample();

    run(&mailbox, "apagar 3", ALL);

    assert_eq!(ids(&mailbox, &Place::Trash), ["3"]);
}

#[test]
fn archiving_moves_to_the_archive() {
    let mailbox = sample();

    run(&mailbox, "arquivar 2", ALL);

    assert_eq!(ids(&mailbox, &Place::Archive), ["2"]);
}

#[test]
fn marking_as_read_clears_the_unread_mark() {
    let mailbox = sample();
    let unread = mailbox
        .list(&Place::Inbox, 100)
        .unwrap()
        .messages
        .into_iter()
        .find(|m| m.unread)
        .unwrap();

    run(&mailbox, &format!("marcar {} lida", unread.id), CAUTIOUS);

    assert!(!mailbox.message(&unread.id).unwrap().unread);
}

#[test]
fn a_draft_answering_a_message_goes_to_the_window_with_its_subject() {
    let reply = run(&sample(), "rascunho --responder 1 --texto Combinado", ALL);

    let draft = reply.compose.unwrap();
    assert_eq!(
        (draft.subject.as_str(), draft.body.as_str(), draft.answers),
        (
            "Re: Proposta revisada do contrato",
            "Combinado",
            Some(("1".to_owned(), Respond::Reply))
        )
    );
}

#[test]
fn a_reply_draft_goes_from_the_account_the_message_came_to() {
    let mailbox = sample();
    let account = mailbox.message("1").unwrap().account;
    mailbox.set_identities(
        ["Outra", account.as_str()]
            .into_iter()
            .enumerate()
            .map(|(n, account)| Identity {
                id: format!("id-{n}"),
                account: account.into(),
                line: format!("Ana <ana{n}@example.com>"),
                signature: String::new(),
                sign_replies: false,
                sign_forwards: false,
            })
            .collect(),
    );

    let reply = run(&mailbox, "rascunho --responder 1 --texto Combinado", ALL);

    assert_eq!(reply.compose.unwrap().from, "id-1");
}

#[test]
fn a_new_draft_takes_its_recipient_and_subject() {
    let reply = run(
        &sample(),
        "rascunho --para ana@example.com --assunto Oi --texto Tudo",
        ALL,
    );

    let draft = reply.compose.unwrap();
    assert_eq!((draft.to.as_str(), draft.subject.as_str()), ("ana@example.com", "Oi"));
}

#[test]
fn sending_goes_out_when_the_settings_allow_it() {
    let mailbox = sample();

    run(&mailbox, "enviar --para ana@example.com --assunto Oi --texto Tudo", ALL);

    assert_eq!(mailbox.list(&Place::Sent, 10).unwrap().messages.len(), 1);
}

#[test]
fn sending_becomes_a_draft_when_the_settings_do_not_allow_it() {
    let mailbox = sample();

    let reply = run(
        &mailbox,
        "enviar --para ana@example.com --assunto Oi --texto Tudo",
        CAUTIOUS,
    );

    assert!(reply.compose.is_some() && mailbox.list(&Place::Sent, 10).unwrap().messages.is_empty());
}

#[test]
fn the_agenda_lists_the_days_events() {
    let reply = run(&sample(), "agenda 2026-12-14 --dias 7", ALL);

    assert!(reply.ok && reply.text.lines().count() > 1, "{}", reply.text);
}

#[test]
fn the_folders_are_listed_with_their_ids() {
    let mailbox = sample();
    let id = mailbox.folder_new(None, "Assinaturas").unwrap();

    let reply = run(&mailbox, "pastas", ALL);

    assert!(
        reply
            .text
            .lines()
            .any(|l| l.starts_with(&format!("{id}\t")) && l.contains("Assinaturas"))
    );
}

#[test]
fn an_unknown_command_fails_and_points_to_the_help() {
    let reply = run(&sample(), "voar", ALL);

    assert!(!reply.ok && reply.text.contains("pmail ajuda"), "{}", reply.text);
}

#[test]
fn a_search_counts_once_in_the_agents_history_however_much_it_finds() {
    let reply = run(&sample(), "listar -n 5", ALL);

    assert_eq!(reply.done.map(|(kind, count)| (kind.key(), count)), Some(("busca", 1)));
}

#[test]
fn the_help_names_every_command() {
    let reply = run(&sample(), "ajuda", ALL);

    for command in [
        "listar", "buscar", "ler", "mover", "arquivar", "apagar", "marcar", "rascunho", "enviar", "agenda",
    ] {
        assert!(reply.text.contains(command), "{command}");
    }
}

// pmail admin

/// Runs an admin command over the sample organization; the reply, and the organization to check.
fn admin(line: &str, allowed: Allowed) -> (cli::Reply, std::sync::Arc<SampleOrganization>) {
    let organizations = SampleOrganizations::new();
    let args: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
    let reply = cli::run(&args, &sample(), &organizations, allowed);
    (reply, organizations.sample())
}

#[test]
fn administering_is_refused_when_the_settings_do_not_allow_it() {
    let (reply, org) = admin("admin criar-grupo Suporte", CAUTIOUS);

    assert_eq!((reply.ok, org.kept_groups().len()), (false, 2));
}

#[test]
fn the_groups_are_listed_with_their_addresses() {
    let (reply, _) = admin("admin grupos", ALL);

    assert!(
        reply.text.lines().any(|l| l.contains("vendas@exemplo.com.br")),
        "{}",
        reply.text
    );
}

#[test]
fn a_group_is_made_by_its_name() {
    let (reply, org) = admin("admin criar-grupo Suporte", ALL);

    assert!(org.kept_groups().iter().any(|g| g.name == "Suporte"), "{}", reply.text);
}

#[test]
fn a_member_is_added_by_alias() {
    let (reply, org) = admin("admin adicionar-membro g-vendas bruno.lima", ALL);

    assert!(
        org.member_ids("g-vendas").contains(&"m-bruno".to_owned()),
        "{}",
        reply.text
    );
}

#[test]
fn a_member_that_could_not_be_added_should_fail_the_command() {
    let (reply, org) = admin("admin adicionar-membro g-vendas bruno.lima ninguem.aqui", ALL);

    assert_eq!(
        (reply.ok, org.member_ids("g-vendas").contains(&"m-bruno".to_owned())),
        (false, true),
        "{}",
        reply.text
    );
}

#[test]
fn a_reset_answers_the_password_it_made() {
    let (reply, org) = admin("admin resetar-senha ana.souza --trocar", ALL);

    let ana = org
        .kept_users()
        .into_iter()
        .find(|u| u.account == "ana.souza")
        .expect("the user");
    assert_eq!(
        (reply.text.contains(SAMPLE_PASSWORD), ana.must_change),
        (true, true),
        "{}",
        reply.text
    );
}

fn asked(words: &[&str]) -> Launch {
    let args: Vec<String> = words.iter().map(|&w| w.to_owned()).collect();
    cli::launch(&args)
}

#[test]
fn only_a_launch_with_no_words_opens_the_window() {
    for (words, launch) in [
        (&[][..], Launch::Window),
        (&["--sample"], Launch::Sample),
        (&["--background"], Launch::Background),
        (&["--headless"], Launch::Headless),
        (&["pastas"], Launch::Command),
        (&["buscar", "--background"], Launch::Command),
        (&["entrar", "Pessoal"], Launch::Command),
        (&["--help"], Launch::Help),
        (&["ajuda"], Launch::Help),
        (&["--version"], Launch::Version),
        (&["--versao"], Launch::Unknown("--versao".into())),
        (&["filtrar", "--background"], Launch::Unknown("filtrar".into())),
    ] {
        assert_eq!(asked(words), launch, "{words:?}");
    }
}

/// The sample with a folder "Avisos"; the folder's id.
fn with_folder() -> (Sample, String) {
    let mailbox = sample();
    let id = mailbox.folder_new(None, "Avisos").unwrap();
    (mailbox, id)
}

#[test]
fn a_filter_keeps_every_condition_it_was_given() {
    let (mailbox, folder) = with_folder();

    let reply = run(
        &mailbox,
        "filtro criar --pasta avisos --de a@x.com --de b.com --assunto build --exceto-assunto urgente --nome Builds \
         --manter-na-entrada",
        ALL,
    );

    assert!(reply.ok, "{}", reply.text);
    let filter = mailbox.filters("Trabalho").unwrap().remove(0);
    assert_eq!(
        (filter.name.as_str(), filter.folder, filter.keep),
        ("Builds", folder, true)
    );
    assert_eq!(filter.when.from, ["a@x.com", "b.com"]);
    assert_eq!(filter.when.subject, ["build"]);
    assert_eq!(filter.unless.subject, ["urgente"]);
}

#[test]
fn a_filter_is_not_created_when_it_would_do_more_than_was_asked() {
    let (mailbox, _) = with_folder();

    for (line, allowed) in [
        ("filtro criar --pasta Avisos", ALL),
        ("filtro criar --pasta Avisos --exceto-de a@x.com", ALL),
        ("filtro criar --pasta Avisos --de a@x.com --asunto build", ALL),
        ("filtro criar --pasta Avisos --de --assunto build", ALL),
        ("filtro criar --pasta Avisos --de a@x.com --assunto", ALL),
        ("filtro criar --pasta Outra --de a@x.com", ALL),
        ("filtro criar --pasta Avisos --de a@x.com", CAUTIOUS),
    ] {
        assert!(!run(&mailbox, line, allowed).ok, "{line}");
    }
    assert_eq!(mailbox.filters("Trabalho").unwrap(), []);
}

#[test]
fn filters_are_listed_with_their_account_and_folder_and_removed_by_id() {
    let (mailbox, folder) = with_folder();
    run(
        &mailbox,
        "filtro criar --pasta Avisos --de a@x.com --exceto-assunto urgente",
        ALL,
    );
    let id = mailbox.filters("Trabalho").unwrap().remove(0).id;

    let listed = run(&mailbox, "filtros trabalho", ALL).text;
    let line = listed.lines().find(|l| l.starts_with(&id)).unwrap_or_default();
    for part in [
        "\tTrabalho\t",
        "de: a@x.com",
        "exceto assunto: urgente",
        &format!("Avisos ({folder})"),
    ] {
        assert!(line.contains(part), "{part}: {listed}");
    }
    assert!(!run(&mailbox, "filtros pessoal", ALL).text.contains(&id));

    assert!(run(&mailbox, &format!("filtro apagar {id}"), ALL).ok);
    assert_eq!(mailbox.filters("Trabalho").unwrap(), []);
}

#[test]
fn a_folder_is_made_under_another_and_renamed() {
    let (mailbox, folder) = with_folder();

    assert!(run(&mailbox, "pasta criar Builds --em Avisos", ALL).ok);
    assert!(run(&mailbox, &format!("pasta renomear {folder} --nome Alertas"), ALL).ok);
    assert!(!run(&mailbox, "pasta criar Outra --em Trabalho", CAUTIOUS).ok);

    let own: Vec<(String, u32)> = mailbox
        .folders()
        .unwrap()
        .into_iter()
        .filter(|f| !f.account)
        .map(|f| (f.name, f.depth))
        .collect();
    assert_eq!(own, [("Alertas".to_owned(), 1), ("Builds".to_owned(), 2)]);
}

#[test]
fn the_folders_say_how_many_messages_each_holds() {
    let (mailbox, folder) = with_folder();
    run(&mailbox, "mover 1 2 --para Avisos", ALL);

    let reply = run(&mailbox, "pastas", ALL);

    let line = reply.text.lines().find(|l| l.starts_with(&folder)).unwrap_or_default();
    assert!(line.ends_with("\t2"), "{}", reply.text);
}

#[test]
fn a_sign_in_answers_googles_page_for_a_google_account_only() {
    let accounts = common::FakeAccounts::default();
    for (name, email, server) in [
        ("Pessoal", "ana@gmail.com", AccountServer::Google),
        (
            "Trabalho",
            "ana@exemplo.com.br",
            AccountServer::Exchange {
                url: "https://mail.exemplo.com.br/EWS/Exchange.asmx".into(),
                username: "ana".into(),
            },
        ),
    ] {
        accounts.keep(&NewAccount {
            name: name.into(),
            full_name: "Ana Lima".into(),
            email: email.into(),
            server,
        });
    }
    let sign_in = SignIn::default();
    let enter = |words: &[&str]| {
        let args: Vec<String> = words.iter().map(|&w| w.to_owned()).collect();
        sign_in.run(&args, &accounts)
    };

    assert!(!enter(&[]).ok);
    assert!(!enter(&["trabalho"]).ok);
    let begun = enter(&["pessoal"]);
    assert!(
        begun.ok && begun.text.contains(&common::google_url("ana@gmail.com")),
        "{}",
        begun.text
    );
    assert!(!enter(&["outra"]).ok);
    assert_eq!(accounts.list().len(), 2);
}

#[test]
fn only_the_folders_with_nothing_in_them_are_removed() {
    let (mailbox, used) = with_folder();
    assert!(run(&mailbox, "filtro criar --pasta Avisos --de a@x.com", ALL).ok);
    for name in ["Vazia", "Outra"] {
        assert!(run(&mailbox, &format!("pasta criar {name} --em Trabalho"), ALL).ok);
    }

    let listed = run(&mailbox, "pastas vazias trabalho", ALL).text;
    let state = |name: &str| listed.lines().find(|l| l.contains(name)).unwrap_or_default().to_owned();
    assert!(state("Vazia").ends_with("pode apagar"), "{listed}");
    assert!(state("Avisos").contains("fica: "), "{listed}");

    assert!(!run(&mailbox, "pasta apagar Vazia", CAUTIOUS).ok);
    assert!(!run(&mailbox, "pasta apagar Vazia Nenhuma", ALL).ok);
    assert!(
        run(&mailbox, "pastas", ALL).text.contains("Vazia"),
        "a mistyped name removes nothing"
    );

    let reply = run(&mailbox, "pasta apagar Vazia Avisos Outra", ALL);

    assert!(!reply.ok, "one stayed");
    assert_eq!(reply.done, Some((cli::Done::Organized, 2)));
    let left = run(&mailbox, "pastas", ALL).text;
    assert!(
        left.contains(&used) && !left.contains("Vazia") && !left.contains("Outra"),
        "{left}"
    );
}

fn phone(label: &str, number: &str) -> Phone {
    Phone {
        label: label.into(),
        number: number.into(),
    }
}

#[test]
fn repeated_phones_are_shown_first_and_go_only_by_contact() {
    let mailbox = sample();
    let (mobile, home) = (
        phone("MobilePhone", "+55 62 99999-0000"),
        phone("HomePhone", "62 99999-0000"),
    );
    mailbox.set_phones(vec![
        ContactPhones {
            id: "1:ana".into(),
            name: "Ana".into(),
            phones: vec![mobile.clone(), home.clone(), phone("BusinessPhone", "9999-0000")],
            repeats: vec![Repeat {
                kept: mobile.clone(),
                gone: vec![home],
            }],
        },
        ContactPhones {
            id: "1:bia".into(),
            name: "Bia".into(),
            phones: vec![mobile],
            repeats: Vec::new(),
        },
    ]);

    let shown = run(&mailbox, "contatos duplicados trabalho", ALL).text;
    assert!(
        shown.contains("1:ana\tAna\t+55 62 99999-0000 (celular)\t62 99999-0000 (residencial)"),
        "{shown}"
    );
    assert!(shown.contains("Ana | Bia"), "the same number in two contacts: {shown}");
    assert!(shown.contains("parecidos em Ana"), "{shown}");

    assert!(!run(&mailbox, "contatos limpar 1:ana", CAUTIOUS).ok);
    assert!(!run(&mailbox, "contatos limpar", ALL).ok);
    let reply = run(&mailbox, "contatos limpar 1:ana 1:bia", ALL);
    assert_eq!((reply.ok, reply.done), (false, Some((cli::Done::Organized, 1))));
    assert!(
        reply.text.contains("62 99999-0000 (residencial)"),
        "what went is said: {}",
        reply.text
    );
    assert!(
        !run(&mailbox, "contatos duplicados trabalho", ALL)
            .text
            .contains("1:ana")
    );
}
