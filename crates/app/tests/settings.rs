//! The settings and what they change: reading, deleting, the signature, the send question, the account's server.

mod common;

use std::time::Duration;

use gpui_kit::TestAppContext;
use pmail_app::prefs::Prefs;
use pmail_app::source::{Mailbox as _, Place};

fn unread(app: &common::Harness, id: &str) -> bool {
    app.stored(&Place::Inbox)
        .into_iter()
        .find(|m| m.id == id)
        .is_some_and(|m| m.unread)
}

#[gpui_kit::test]
fn the_gear_should_open_the_account_settings(cx: &mut TestAppContext) {
    let app = common::open(cx);

    app.click(cx, "account-edit");

    assert_eq!(
        app.label(cx, "settings-title").as_deref(),
        Some("Configurações da conta - Trabalho")
    );
}

#[gpui_kit::test]
fn a_pane_in_the_tree_should_title_the_page(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "account-edit");

    app.click(cx, "settings-server");

    assert_eq!(
        app.label(cx, "settings-title").as_deref(),
        Some("Configurações do servidor")
    );
}

#[gpui_kit::test]
fn escape_should_close_the_settings(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "account-edit");

    app.press(cx, "escape");

    assert!(!app.shows(cx, "settings-title"));
}

#[gpui_kit::test]
fn the_close_button_should_close_the_settings(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "account-edit");

    app.click(cx, "settings-close");

    assert!(!app.shows(cx, "settings-title"));
}

#[gpui_kit::test]
fn turning_off_auto_read_should_leave_an_opened_message_unread(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "account-edit");
    app.click(cx, "settings-general");
    app.click(cx, "settings-auto-read");
    app.press(cx, "escape");

    app.click(cx, "message-2");

    assert!(unread(&app, "2"));
}

#[gpui_kit::test]
fn the_read_delay_should_keep_the_message_unread_at_first(cx: &mut TestAppContext) {
    let app = common::open_with(
        cx,
        Prefs {
            read_delay: true,
            ..common::quick()
        },
    );

    app.click(cx, "message-2");

    assert!(unread(&app, "2"));
}

#[gpui_kit::test]
fn the_read_delay_should_mark_the_message_read_when_its_seconds_pass(cx: &mut TestAppContext) {
    let app = common::open_with(
        cx,
        Prefs {
            read_delay: true,
            read_seconds: 5,
            ..common::quick()
        },
    );
    app.click(cx, "message-2");

    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();

    assert!(!unread(&app, "2"));
}

#[gpui_kit::test]
fn leaving_a_message_before_its_delay_should_keep_it_unread(cx: &mut TestAppContext) {
    let app = common::open_with(
        cx,
        Prefs {
            read_delay: true,
            read_seconds: 5,
            ..common::quick()
        },
    );
    app.click(cx, "message-2");
    app.click(cx, "message-3");

    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();

    assert!(unread(&app, "2"));
}

#[gpui_kit::test]
fn a_changed_setting_should_reach_the_window(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "account-edit");
    app.click(cx, "settings-composition");

    app.click(cx, "settings-sign-forwards");

    assert!(app.prefs(cx).sign_forwards);
}

#[gpui_kit::test]
fn deleting_at_once_should_leave_the_trash_empty(cx: &mut TestAppContext) {
    let app = common::open_with(
        cx,
        Prefs {
            delete_now: true,
            ..common::quick()
        },
    );
    app.click(cx, "message-1");

    app.press(cx, "delete");

    assert_eq!(app.stored_ids(&Place::Trash), Vec::<String>::new());
}

#[gpui_kit::test]
fn deleting_at_once_should_take_the_message_out_of_the_inbox(cx: &mut TestAppContext) {
    let app = common::open_with(
        cx,
        Prefs {
            delete_now: true,
            ..common::quick()
        },
    );
    app.click(cx, "message-1");

    app.press(cx, "delete");

    assert!(!app.stored_ids(&Place::Inbox).contains(&"1".to_owned()));
}

#[gpui_kit::test]
fn deleting_in_the_trash_should_remove_the_message(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");
    app.press(cx, "delete");
    app.click(cx, "box-trash");
    app.click(cx, "message-1");

    app.press(cx, "delete");

    assert_eq!(app.stored_ids(&Place::Trash), Vec::<String>::new());
}

#[gpui_kit::test]
fn the_signature_should_go_out_with_a_new_message(cx: &mut TestAppContext) {
    let app = common::open_with(
        cx,
        Prefs {
            signature: "Ana Souza".into(),
            ..common::quick()
        },
    );
    app.press(cx, "ctrl-n");
    app.type_text(cx, "bia@example.com");
    app.click(cx, "compose-subject");
    app.type_text(cx, "Assinada");

    app.click(cx, "compose-send");

    let sent = app.stored(&Place::Sent);
    assert!(sent[0].body.ends_with("\n-- \nAna Souza"), "{:?}", sent[0].body);
}

#[gpui_kit::test]
fn a_reply_should_leave_the_signature_out_when_told_to(cx: &mut TestAppContext) {
    let app = common::open_with(
        cx,
        Prefs {
            signature: "Ana Souza".into(),
            sign_replies: false,
            ..common::quick()
        },
    );
    app.click(cx, "message-2");
    app.press(cx, "ctrl-r");

    app.click(cx, "compose-send");

    let sent = app.stored(&Place::Sent);
    assert!(!sent[0].body.contains("Ana Souza"), "{:?}", sent[0].body);
}

#[gpui_kit::test]
fn the_identity_should_show_as_the_sender(cx: &mut TestAppContext) {
    let app = common::open_with(
        cx,
        Prefs {
            full_name: "Ana Souza".into(),
            email: "ana@example.com".into(),
            ..common::quick()
        },
    );

    app.press(cx, "ctrl-n");

    assert_eq!(
        app.label(cx, "compose-from").as_deref(),
        Some("Ana Souza <ana@example.com>")
    );
}

#[gpui_kit::test]
fn ctrl_enter_should_ask_before_sending(cx: &mut TestAppContext) {
    let app = common::open_with(cx, Prefs::default());
    app.press(cx, "ctrl-n");
    app.type_text(cx, "bia@example.com");

    app.press(cx, "ctrl-enter");

    assert!(app.shows(cx, "send-confirm"));
}

#[gpui_kit::test]
fn ctrl_enter_should_not_send_before_the_answer(cx: &mut TestAppContext) {
    let app = common::open_with(cx, Prefs::default());
    app.press(cx, "ctrl-n");
    app.type_text(cx, "bia@example.com");

    app.press(cx, "ctrl-enter");

    assert_eq!(app.stored(&Place::Sent).len(), 0);
}

#[gpui_kit::test]
fn answering_send_should_send(cx: &mut TestAppContext) {
    let app = common::open_with(cx, Prefs::default());
    app.press(cx, "ctrl-n");
    app.type_text(cx, "bia@example.com");
    app.press(cx, "ctrl-enter");

    app.click(cx, "send-confirm-yes");

    assert_eq!(app.stored(&Place::Sent).len(), 1);
}

#[gpui_kit::test]
fn enter_should_answer_send(cx: &mut TestAppContext) {
    let app = common::open_with(cx, Prefs::default());
    app.press(cx, "ctrl-n");
    app.type_text(cx, "bia@example.com");
    app.press(cx, "ctrl-enter");

    app.press(cx, "enter");

    assert_eq!(app.stored(&Place::Sent).len(), 1);
}

#[gpui_kit::test]
fn cancelling_the_question_should_keep_the_draft_open(cx: &mut TestAppContext) {
    let app = common::open_with(cx, Prefs::default());
    app.press(cx, "ctrl-n");
    app.type_text(cx, "bia@example.com");
    app.press(cx, "ctrl-enter");

    app.click(cx, "send-confirm-no");

    assert!(app.shows(cx, "compose-send") && !app.shows(cx, "send-confirm"));
}

#[gpui_kit::test]
fn the_send_button_should_not_ask(cx: &mut TestAppContext) {
    let app = common::open_with(cx, Prefs::default());
    app.press(cx, "ctrl-n");
    app.type_text(cx, "bia@example.com");

    app.click(cx, "compose-send");

    assert_eq!(app.stored(&Place::Sent).len(), 1);
}

/// Opens the server settings and types the form.
fn server_form(app: &common::Harness, cx: &mut TestAppContext, password: &str) {
    app.click(cx, "account-edit");
    app.click(cx, "settings-server");
    app.click(cx, "account-url");
    app.type_text(cx, common::SERVER);
    app.click(cx, "account-user");
    app.type_text(cx, common::USER);
    app.click(cx, "account-password");
    app.type_text(cx, password);
}

#[gpui_kit::test]
fn testing_a_good_server_should_say_it_connected(cx: &mut TestAppContext) {
    let app = common::open(cx);
    server_form(&app, cx, common::PASSWORD);

    app.click(cx, "account-check");

    assert_eq!(
        app.label(cx, "account-note").as_deref(),
        Some("Conectado: o servidor aceitou o usuário e a senha.")
    );
}

#[gpui_kit::test]
fn testing_a_wrong_password_should_say_why(cx: &mut TestAppContext) {
    let app = common::open(cx);
    server_form(&app, cx, "errada");

    app.click(cx, "account-check");

    assert_eq!(
        app.label(cx, "account-note").as_deref(),
        Some("o servidor recusou o usuário ou a senha")
    );
}

#[gpui_kit::test]
fn saving_should_keep_the_account(cx: &mut TestAppContext) {
    let app = common::open(cx);
    server_form(&app, cx, common::PASSWORD);

    app.click(cx, "account-save");

    let saved = app.accounts.saved.lock().expect("the lock").clone().map(|f| f.user);
    assert_eq!(saved.as_deref(), Some(common::USER));
}

#[gpui_kit::test]
fn saving_should_read_mail_from_the_saved_account(cx: &mut TestAppContext) {
    let app = common::open(cx);
    server_form(&app, cx, common::PASSWORD);
    app.click(cx, "account-save");
    app.press(cx, "escape");
    app.click(cx, "message-1");

    app.press(cx, "a");

    // The archive happened in the mailbox the save opened, not in the first one.
    assert_eq!(
        (
            app.accounts.opens.list(&Place::Archive, 50).map(|l| l.messages.len()),
            app.stored(&Place::Archive).len()
        ),
        (Ok(1), 0)
    );
}

#[gpui_kit::test]
fn a_refused_save_should_keep_the_old_account(cx: &mut TestAppContext) {
    let app = common::open(cx);
    server_form(&app, cx, "errada");

    app.click(cx, "account-save");

    assert!(app.accounts.saved.lock().expect("the lock").is_none());
}
