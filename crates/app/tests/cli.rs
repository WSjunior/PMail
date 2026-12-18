//! The `pmail` commands an agent runs, over the sample mailbox: what each one answers and what it changes.

use chrono::NaiveDate;
use pmail_app::cli::{self, Allowed};
use pmail_app::organization::{SAMPLE_PASSWORD, SampleOrganization, SampleOrganizations};
use pmail_app::source::{Identity, Mailbox, Place, Respond, Sample};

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
fn a_launch_runs_a_command_only_when_its_first_word_is_one() {
    assert_eq!(
        ["buscar", "--background", "ajuda", "fatura"].map(cli::is_command),
        [true, false, true, false]
    );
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
