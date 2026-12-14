//! What the client checks before it reaches the server: a draft's recipients and a folder's name.

use pmail_ews::Error;
use pmail_ews::client::{self, Draft};
use pmail_ews::soap::Respond;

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
