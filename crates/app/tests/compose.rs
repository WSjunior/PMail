//! Writing mail: a new message, a reply, the quick replies, and what the sheet refuses.

mod common;

use gpui_kit::TestAppContext;
use pmail_app::source::Place;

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
