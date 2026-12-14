//! Writing mail: a new message, a reply, the quick replies, and what the sheet refuses.

mod common;

use std::sync::Arc;

use gpui_kit::TestAppContext;
use pmail_app::source::{Draft, Identity, Place, Sample};
use pmail_core::Message;

/// Opens a new message and fills its fields: the recipient takes the focus first, Tab walks to the next field.
fn write(app: &common::Harness, cx: &mut TestAppContext, to: &str, subject: &str) {
    app.press(cx, "ctrl-n");
    app.type_text(cx, to);
    app.click(cx, "compose-subject");
    app.type_text(cx, subject);
}

#[gpui_kit::test]
fn ctrl_n_should_open_a_new_message(cx: &mut TestAppContext) {
    let app = common::open(cx);

    app.press(cx, "ctrl-n");

    assert!(app.shows(cx, "compose-send"));
}

#[gpui_kit::test]
fn sending_should_file_the_message_in_sent(cx: &mut TestAppContext) {
    let app = common::open(cx);
    write(&app, cx, "ana@example.com", "Teste de envio");

    app.press(cx, "ctrl-enter");

    let subjects: Vec<String> = app.stored(&Place::Sent).into_iter().map(|m| m.subject).collect();
    assert_eq!(subjects, ["Teste de envio"]);
}

#[gpui_kit::test]
fn sending_should_close_the_sheet(cx: &mut TestAppContext) {
    let app = common::open(cx);
    write(&app, cx, "ana@example.com", "Teste de envio");

    app.click(cx, "compose-send");

    assert!(!app.shows(cx, "compose-send"));
}

#[gpui_kit::test]
fn sending_should_say_it_went(cx: &mut TestAppContext) {
    let app = common::open(cx);
    write(&app, cx, "ana@example.com", "Teste de envio");

    app.click(cx, "compose-send");

    assert_eq!(app.toast(cx).as_deref(), Some("Mensagem enviada"));
}

#[gpui_kit::test]
fn a_message_without_a_recipient_should_not_go(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.press(cx, "ctrl-n");

    app.click(cx, "compose-send");

    assert_eq!(app.stored(&Place::Sent).len(), 0);
}

#[gpui_kit::test]
fn a_message_without_a_recipient_should_say_why(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.press(cx, "ctrl-n");

    app.click(cx, "compose-send");

    assert_eq!(
        app.label(cx, "compose-problem").as_deref(),
        Some("Informe ao menos um destinatário.")
    );
}

#[gpui_kit::test]
fn escape_should_close_the_sheet(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.press(cx, "ctrl-n");

    app.press(cx, "escape");

    assert!(!app.shows(cx, "compose-send"));
}

#[gpui_kit::test]
fn a_reply_should_answer_the_sender(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");

    app.press(cx, "ctrl-r");

    assert_eq!(
        app.value(cx, "compose-to").as_deref(),
        Some("marina@estudiocosta.com.br")
    );
}

#[gpui_kit::test]
fn a_reply_should_prefix_the_subject(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");

    app.click(cx, "act-reply");

    assert_eq!(
        app.value(cx, "compose-subject").as_deref(),
        Some("Re: Proposta revisada do contrato")
    );
}

#[gpui_kit::test]
fn a_forward_should_leave_the_recipient_empty(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");

    app.press(cx, "ctrl-l");

    assert_eq!(app.value(cx, "compose-to").as_deref(), Some(""));
}

#[gpui_kit::test]
fn a_quick_reply_should_send_its_words(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");
    app.click(cx, "quick-reply-0");

    app.press(cx, "ctrl-enter");

    let bodies: Vec<String> = app.stored(&Place::Sent).into_iter().map(|m| m.body).collect();
    assert!(bodies[0].starts_with("Aprovar as mudanças"), "sent {bodies:?}");
}

/// Two accounts to send from: Pessoal signs everything, Trabalho signs new messages only.
fn two_identities() -> Vec<Identity> {
    vec![
        Identity {
            id: "1".into(),
            account: "Pessoal".into(),
            line: "Ana Souza <ana@example.com>".into(),
            signature: "Ana, de casa".into(),
            sign_replies: false,
            sign_forwards: false,
        },
        Identity {
            id: "2".into(),
            account: "Trabalho".into(),
            line: "Ana Souza <ana@empresa.com>".into(),
            signature: "Ana, do trabalho".into(),
            sign_replies: true,
            sign_forwards: true,
        },
    ]
}

fn open_with_identities(cx: &mut TestAppContext) -> common::Harness {
    let sample = Arc::new(Sample::new(common::today()));
    sample.set_identities(two_identities());
    common::open_over(cx, sample.clone(), sample)
}

fn sent(app: &common::Harness) -> Message {
    app.stored(&Place::Sent).into_iter().next().expect("a message was sent")
}

#[gpui_kit::test]
fn a_new_message_should_go_from_the_first_identity(cx: &mut TestAppContext) {
    let app = open_with_identities(cx);

    app.press(cx, "ctrl-n");

    assert_eq!(
        app.label(cx, "compose-from").as_deref(),
        Some("Ana Souza <ana@example.com>")
    );
}

#[gpui_kit::test]
fn a_draft_an_agent_opens_should_go_from_the_identity_it_names(cx: &mut TestAppContext) {
    let app = open_with_identities(cx);
    let draft = Draft {
        from: "2".into(),
        to: "bia@example.com".into(),
        ..Draft::default()
    };

    let view = app.view.clone();
    app.act(cx, |window, cx| {
        view.update(cx, |view, cx| view.open_draft(draft, window, cx));
    });

    assert_eq!(
        app.label(cx, "compose-from").as_deref(),
        Some("Ana Souza <ana@empresa.com>")
    );
}

#[gpui_kit::test]
fn a_new_message_should_carry_the_identitys_signature(cx: &mut TestAppContext) {
    let app = open_with_identities(cx);
    write(&app, cx, "bia@example.com", "Oi");

    app.press(cx, "ctrl-enter");

    assert!(
        sent(&app).body.ends_with("-- \nAna, de casa"),
        "sent {:?}",
        sent(&app).body
    );
}

#[gpui_kit::test]
fn picking_another_identity_should_send_from_its_account(cx: &mut TestAppContext) {
    let app = open_with_identities(cx);
    write(&app, cx, "bia@example.com", "Oi");
    app.click(cx, "compose-from");
    app.click(cx, "compose-from-1");

    app.press(cx, "ctrl-enter");

    assert_eq!(sent(&app).account, "Trabalho");
}

#[gpui_kit::test]
fn picking_another_identity_should_swap_the_signature(cx: &mut TestAppContext) {
    let app = open_with_identities(cx);
    write(&app, cx, "bia@example.com", "Oi");
    app.click(cx, "compose-from");
    app.click(cx, "compose-from-1");

    app.press(cx, "ctrl-enter");

    let body = sent(&app).body;
    assert!(
        body.contains("Ana, do trabalho") && !body.contains("Ana, de casa"),
        "sent {body:?}"
    );
}

#[gpui_kit::test]
fn a_reply_should_leave_the_signature_out_when_the_identity_says_so(cx: &mut TestAppContext) {
    let app = open_with_identities(cx);
    app.click(cx, "message-1");
    app.press(cx, "ctrl-r");

    app.press(cx, "ctrl-enter");

    assert!(!sent(&app).body.contains("Ana, de casa"), "sent {:?}", sent(&app).body);
}

#[gpui_kit::test]
fn typing_part_of_a_name_should_suggest_the_address(cx: &mut TestAppContext) {
    let app = common::open(cx);
    let first = app
        .stored(&Place::Inbox)
        .into_iter()
        .next()
        .expect("the sample has mail")
        .from;
    app.press(cx, "ctrl-n");

    app.type_text(cx, &first.name[..3]);

    assert_eq!(
        app.label(cx, "compose-suggestion-0"),
        Some(format!("{} <{}>", first.name, first.address))
    );
}

#[gpui_kit::test]
fn enter_should_take_the_first_suggestion(cx: &mut TestAppContext) {
    let app = common::open(cx);
    let first = app
        .stored(&Place::Inbox)
        .into_iter()
        .next()
        .expect("the sample has mail")
        .from;
    app.press(cx, "ctrl-n");
    app.type_text(cx, &first.name[..3]);

    app.press(cx, "enter");

    assert_eq!(
        app.value(cx, "compose-to"),
        Some(format!("{} <{}>, ", first.name, first.address))
    );
}

#[gpui_kit::test]
fn a_new_message_should_read_the_identities_off_the_ui_thread(cx: &mut TestAppContext) {
    let (app, watched) = common::open_watched(cx, two_identities());

    app.act_watched(cx, &watched, |window, cx| {
        gpui_kit::test::TestWindowExt::press(window, "ctrl-n", cx);
    });

    assert_eq!(
        (watched.on_ui(), app.label(cx, "compose-from")),
        (Vec::new(), Some("Ana Souza <ana@example.com>".to_owned()))
    );
}
