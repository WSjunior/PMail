//! What the client checks before it reaches the server: the verbs it takes, a draft's recipients and a folder's
//! name.

use pmail_ews::Error;
use pmail_ews::client::{self, Action, Draft};
use pmail_ews::soap::Respond;

#[test]
fn every_verb_the_command_takes_is_an_action() {
    let verbs = [
        "read", "unread", "flag", "unflag", "delete", "archive", "trash", "inbox", "sent",
    ];
    let actions = [
        Action::Read,
        Action::Unread,
        Action::Flag,
        Action::Unflag,
        Action::Delete,
        Action::Archive,
        Action::Trash,
        Action::Inbox,
        Action::Sent,
    ];
    for (verb, action) in verbs.iter().zip(actions) {
        assert_eq!(verb.parse::<Action>().unwrap(), action);
    }
    assert_eq!(
        "move:F-acoes".parse::<Action>().unwrap(),
        Action::Move("F-acoes".into())
    );
}

#[test]
fn an_unknown_verb_or_a_move_without_a_folder_is_refused() {
    for verb in ["mark", "move:", ""] {
        let error = verb.parse::<Action>().unwrap_err();
        assert!(matches!(error, Error::Config(ref m) if m == &format!("ação desconhecida: {verb}")));
    }
}

#[test]
fn a_draft_needs_a_recipient() {
    let draft = Draft {
        to: " ; ".into(),
        subject: "Oi".into(),
        ..Draft::default()
    };
    let error = draft.check().unwrap_err();
    assert!(matches!(error, Error::Config(ref m) if m == "o rascunho não tem destinatário"));
    let reply = Draft {
        to: "Ana <ana@example.com>".into(),
        reply: Some(("AAMk-one".into(), Respond::Reply)),
        ..draft
    };
    assert!(reply.check().is_ok());
}

#[test]
fn a_folder_name_is_trimmed_and_cannot_be_blank() {
    assert_eq!(client::folder_name("  Projetos ").unwrap(), "Projetos");
    let error = client::folder_name("   ").unwrap_err();
    assert!(matches!(error, Error::Config(ref m) if m == "a pasta precisa de um nome"));
}
