//! The settings and what they change: the app's settings, each account's pages, Account Setup, the send question.

mod common;

use std::time::Duration;

use gpui_kit::TestAppContext;
use pmail_app::agents::Seen;
use pmail_app::organization::Organizations as _;
use pmail_app::prefs::{Agent, Prefs, Updates};
use pmail_app::source::{Account, AccountServer, Accounts as _, NewAccount, Place};
use pmail_store::{Activity, Endpoint, Security};

fn unread(app: &common::Harness, id: &str) -> bool {
    app.stored(&Place::Inbox)
        .into_iter()
        .find(|m| m.id == id)
        .is_some_and(|m| m.unread)
}

fn exchange() -> AccountServer {
    AccountServer::Exchange {
        url: "https://mail.empresa.com/EWS/Exchange.asmx".into(),
        username: "ana".into(),
    }
}

fn endpoint(host: &str, port: u16) -> Endpoint {
    Endpoint {
        host: host.into(),
        port,
        security: Security::Tls,
        username: "ana@exemplo.com".into(),
        oauth: false,
    }
}

fn imap() -> AccountServer {
    AccountServer::Imap {
        incoming: endpoint("imap.exemplo.com", 993),
        outgoing: endpoint("smtp.exemplo.com", 465),
    }
}

/// Keeps an account in the profile; its id.
fn keep(app: &common::Harness, name: &str, email: &str, server: AccountServer) -> i64 {
    app.accounts.keep(&NewAccount {
        name: name.into(),
        full_name: "Ana Souza".into(),
        email: email.into(),
        server,
    })
}

/// The window with two accounts kept: Trabalho (Exchange, id 1) and Pessoal (IMAP, id 2).
fn with_accounts(cx: &mut TestAppContext) -> common::Harness {
    let app = common::open(cx);
    keep(&app, "Trabalho", "ana@empresa.com", exchange());
    keep(&app, "Pessoal", "ana@exemplo.com", imap());
    app
}

fn kept(app: &common::Harness, id: i64) -> Account {
    app.accounts
        .list()
        .into_iter()
        .find(|a| a.id == id)
        .expect("the account is kept")
}

/// Opens the settings from the rail, then the tree's `page`.
fn open_page(app: &common::Harness, cx: &mut TestAppContext, page: &str) {
    app.click(cx, "rail-settings");
    app.click(cx, page);
}

/// Replaces what the field `id` holds with `text`.
fn retype(app: &common::Harness, cx: &mut TestAppContext, id: &str, text: &str) {
    app.click(cx, id);
    app.press(cx, "ctrl-a");
    app.type_text(cx, text);
}

// The tree.

#[gpui_kit::test]
fn the_rails_gear_should_open_the_general_settings(cx: &mut TestAppContext) {
    let app = common::open(cx);

    app.click(cx, "rail-settings");

    assert_eq!(app.label(cx, "settings-title").as_deref(), Some("Geral"));
}

#[gpui_kit::test]
fn the_tree_should_list_each_account_by_name(cx: &mut TestAppContext) {
    let app = with_accounts(cx);

    app.click(cx, "rail-settings");

    assert_eq!(
        (app.label(cx, "settings-account-1"), app.label(cx, "settings-account-2")),
        (Some("Trabalho".to_owned()), Some("Pessoal".to_owned()))
    );
}

#[gpui_kit::test]
fn each_account_should_have_its_server_and_composition_pages(cx: &mut TestAppContext) {
    let app = with_accounts(cx);

    app.click(cx, "rail-settings");

    assert!(
        app.shows(cx, "settings-server-2")
            && app.shows(cx, "settings-composition-2")
            && app.shows(cx, "settings-add-account")
    );
}

#[gpui_kit::test]
fn an_accounts_gear_should_open_its_settings(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    app.hover(cx, "account-a2");

    app.click(cx, "account-gear-a2");

    assert_eq!(
        app.label(cx, "settings-title").as_deref(),
        Some("Configurações da conta - Pessoal")
    );
}

#[gpui_kit::test]
fn a_page_of_the_tree_should_title_the_page(cx: &mut TestAppContext) {
    let app = with_accounts(cx);

    open_page(&app, cx, "settings-server-1");

    assert_eq!(
        app.label(cx, "settings-title").as_deref(),
        Some("Configurações do servidor")
    );
}

#[gpui_kit::test]
fn escape_should_close_the_settings(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "rail-settings");

    app.press(cx, "escape");

    assert!(!app.shows(cx, "settings-title"));
}

#[gpui_kit::test]
fn the_close_button_should_close_the_settings(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "rail-settings");

    app.click(cx, "settings-close");

    assert!(!app.shows(cx, "settings-title"));
}

// The account's page.

#[gpui_kit::test]
fn the_account_page_should_show_its_identity(cx: &mut TestAppContext) {
    let app = with_accounts(cx);

    open_page(&app, cx, "settings-account-2");

    assert_eq!(
        (app.value(cx, "settings-name"), app.value(cx, "settings-email")),
        (Some("Pessoal".to_owned()), Some("ana@exemplo.com".to_owned()))
    );
}

#[gpui_kit::test]
fn a_renamed_account_should_be_kept_when_its_page_is_left(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-account-1");
    retype(&app, cx, "settings-name", "Empresa");

    app.click(cx, "settings-general");

    assert_eq!(kept(&app, 1).name, "Empresa");
}

#[gpui_kit::test]
fn a_renamed_account_should_show_in_the_tree(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-account-1");
    retype(&app, cx, "settings-name", "Empresa");

    app.click(cx, "settings-general");

    assert_eq!(app.label(cx, "settings-account-1").as_deref(), Some("Empresa"));
}

#[gpui_kit::test]
fn typing_should_not_keep_the_name_before_the_page_is_left(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-account-1");

    retype(&app, cx, "settings-name", "Empresa");

    assert_eq!(kept(&app, 1).name, "Trabalho");
}

#[gpui_kit::test]
fn enter_should_keep_the_identity(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-account-1");
    retype(&app, cx, "settings-organization", "Promédico");

    app.press(cx, "enter");

    assert_eq!(kept(&app, 1).organization, "Promédico");
}

#[gpui_kit::test]
fn closing_should_keep_the_identity(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-account-1");
    retype(&app, cx, "settings-reply-to", "respostas@empresa.com");

    app.click(cx, "settings-close");

    assert_eq!(kept(&app, 1).reply_to, "respostas@empresa.com");
}

#[gpui_kit::test]
fn the_signature_should_be_kept_with_the_identity(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-account-1");
    app.click(cx, "settings-signature");
    app.type_text(cx, "Ana Souza");

    app.click(cx, "settings-close");

    assert_eq!(kept(&app, 1).signature, "Ana Souza");
}

#[gpui_kit::test]
fn the_account_page_should_say_why_its_last_sync_failed(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    app.accounts
        .failed
        .lock()
        .expect("the lock")
        .push((1, "o servidor não respondeu".into()));

    open_page(&app, cx, "settings-account-1");

    assert_eq!(
        app.label(cx, "account-status").as_deref(),
        Some("Última sincronização falhou: o servidor não respondeu")
    );
}

#[gpui_kit::test]
fn moving_an_account_down_should_reorder_the_accounts(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-account-1");

    app.click(cx, "account-down");

    let ids: Vec<i64> = app.accounts.list().iter().map(|a| a.id).collect();
    assert_eq!(ids, [2, 1]);
}

#[gpui_kit::test]
fn the_first_account_should_not_move_up(cx: &mut TestAppContext) {
    let app = with_accounts(cx);

    open_page(&app, cx, "settings-account-1");

    assert!(!app.shows(cx, "account-up") && app.shows(cx, "account-down"));
}

#[gpui_kit::test]
fn removing_an_account_should_ask_first(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-account-1");

    app.click(cx, "account-remove");

    assert!(app.shows(cx, "remove-confirm") && app.accounts.list().len() == 2);
}

#[gpui_kit::test]
fn confirming_should_remove_the_account(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-account-1");
    app.click(cx, "account-remove");

    app.click(cx, "remove-confirm-yes");

    let ids: Vec<i64> = app.accounts.list().iter().map(|a| a.id).collect();
    assert_eq!(ids, [2]);
}

#[gpui_kit::test]
fn a_removed_account_should_leave_the_tree(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-account-1");
    app.click(cx, "account-remove");

    app.click(cx, "remove-confirm-yes");

    assert!(!app.shows(cx, "settings-account-1"));
}

#[gpui_kit::test]
fn cancelling_the_removal_should_keep_the_account(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-account-1");
    app.click(cx, "account-remove");

    app.click(cx, "remove-confirm-no");

    assert!(!app.shows(cx, "remove-confirm") && app.accounts.list().len() == 2);
}

// The server page.

#[gpui_kit::test]
fn the_exchange_server_page_should_show_its_address_and_user(cx: &mut TestAppContext) {
    let app = with_accounts(cx);

    open_page(&app, cx, "settings-server-1");

    assert_eq!(
        (app.value(cx, "server-url"), app.value(cx, "server-user")),
        (
            Some("https://mail.empresa.com/EWS/Exchange.asmx".to_owned()),
            Some("ana".to_owned())
        )
    );
}

#[gpui_kit::test]
fn a_wrong_password_should_show_the_servers_refusal(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-server-1");
    app.click(cx, "server-password");
    app.type_text(cx, "errada");

    app.click(cx, "server-save");

    assert_eq!(
        app.label(cx, "server-note").as_deref(),
        Some("o servidor recusou o usuário ou a senha")
    );
}

#[gpui_kit::test]
fn a_refused_save_should_keep_the_old_server(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-server-1");
    retype(&app, cx, "server-user", "outro");
    app.click(cx, "server-password");
    app.type_text(cx, "errada");

    app.click(cx, "server-save");

    assert_eq!(kept(&app, 1).server, exchange());
}

#[gpui_kit::test]
fn the_right_password_should_save_the_server(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-server-1");
    retype(&app, cx, "server-user", "EMPRESA\\ana");
    app.click(cx, "server-password");
    app.type_text(cx, common::PASSWORD);

    app.click(cx, "server-save");

    assert_eq!(
        kept(&app, 1).server,
        AccountServer::Exchange {
            url: "https://mail.empresa.com/EWS/Exchange.asmx".into(),
            username: "EMPRESA\\ana".into(),
        }
    );
}

#[gpui_kit::test]
fn a_saved_server_should_say_so(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-server-1");
    app.click(cx, "server-password");
    app.type_text(cx, common::PASSWORD);

    app.click(cx, "server-save");

    assert_eq!(
        app.label(cx, "server-note").as_deref(),
        Some("Configurações do servidor salvas.")
    );
}

#[gpui_kit::test]
fn the_password_should_be_kept_with_the_server(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-server-1");
    app.click(cx, "server-password");
    app.type_text(cx, common::PASSWORD);

    app.click(cx, "server-save");

    assert_eq!(
        app.accounts.passwords.lock().expect("the lock").clone(),
        [(1, common::PASSWORD.to_owned())]
    );
}

#[gpui_kit::test]
fn the_imap_server_page_should_show_both_servers(cx: &mut TestAppContext) {
    let app = with_accounts(cx);

    open_page(&app, cx, "settings-server-2");

    assert_eq!(
        (app.value(cx, "server-in-host"), app.value(cx, "server-out-port")),
        (Some("imap.exemplo.com".to_owned()), Some("465".to_owned()))
    );
}

#[gpui_kit::test]
fn the_connection_security_should_be_saved(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-server-2");
    app.click(cx, "server-in-starttls");
    retype(&app, cx, "server-in-port", "143");
    app.click(cx, "server-password");
    app.type_text(cx, common::PASSWORD);

    app.click(cx, "server-save");

    let AccountServer::Imap { incoming, .. } = kept(&app, 2).server else {
        panic!("still IMAP");
    };
    assert_eq!((incoming.port, incoming.security), (143, Security::StartTls));
}

#[gpui_kit::test]
fn an_unchecked_interval_should_be_kept_when_the_page_is_left(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-server-1");
    app.click(cx, "server-check-new");

    app.click(cx, "settings-general");

    assert!(!kept(&app, 1).check_new);
}

#[gpui_kit::test]
fn the_interval_should_be_kept_when_the_page_is_left(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-server-1");
    retype(&app, cx, "server-minutes", "3");

    app.click(cx, "settings-general");

    assert_eq!(kept(&app, 1).check_minutes, 3);
}

#[gpui_kit::test]
fn removing_at_once_should_be_kept_when_the_page_is_left(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-server-1");
    app.click(cx, "server-delete-now");

    app.click(cx, "settings-general");

    assert!(kept(&app, 1).delete_now);
}

#[gpui_kit::test]
fn check_now_should_sync_the_account(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-server-2");

    app.click(cx, "server-sync");

    assert_eq!(app.accounts.synced.lock().expect("the lock").clone(), [2]);
}

#[gpui_kit::test]
fn a_google_account_should_say_who_it_is_signed_in_as(cx: &mut TestAppContext) {
    let app = common::open(cx);
    keep(&app, "Gmail", "ana@gmail.com", AccountServer::Google);

    open_page(&app, cx, "settings-server-1");

    assert_eq!(
        app.label(cx, "server-google-user").as_deref(),
        Some("Conectada como ana@gmail.com")
    );
}

#[gpui_kit::test]
fn signing_in_to_google_again_should_name_the_account(cx: &mut TestAppContext) {
    let app = common::open(cx);
    keep(&app, "Gmail", "ana@gmail.com", AccountServer::Google);
    open_page(&app, cx, "settings-server-1");

    app.click(cx, "server-google-again");

    assert_eq!(
        app.accounts.begun.lock().expect("the lock").clone(),
        Some(("Gmail".into(), "Ana Souza".into(), "ana@gmail.com".into(), Some(1)))
    );
}

#[gpui_kit::test]
fn signing_in_to_google_again_should_wait_for_the_browser(cx: &mut TestAppContext) {
    let app = common::open(cx);
    keep(&app, "Gmail", "ana@gmail.com", AccountServer::Google);
    open_page(&app, cx, "settings-server-1");

    app.click(cx, "server-google-again");

    assert_eq!(
        app.label(cx, "server-note").as_deref(),
        Some("Aguardando o login no navegador…")
    );
}

// Composition & Addressing.

#[gpui_kit::test]
fn signing_forwards_should_be_kept_when_the_page_is_left(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-composition-1");
    app.click(cx, "settings-sign-forwards");

    app.click(cx, "settings-general");

    assert!(kept(&app, 1).sign_forwards);
}

#[gpui_kit::test]
fn leaving_replies_unsigned_should_be_kept_on_close(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-composition-1");
    app.click(cx, "settings-sign-replies");

    app.click(cx, "settings-close");

    assert!(!kept(&app, 1).sign_replies);
}

// Account Setup.

/// Types Account Setup's fields and presses Continuar, with `found` as what the lookup answers.
fn set_up(
    app: &common::Harness,
    cx: &mut TestAppContext,
    email: &str,
    password: &str,
    found: Result<Vec<AccountServer>, String>,
) {
    *app.accounts.found.lock().expect("the lock") = Some(found);
    open_page(app, cx, "settings-add-account");
    app.click(cx, "add-name");
    app.type_text(cx, "Ana Souza");
    app.click(cx, "add-email");
    app.type_text(cx, email);
    app.click(cx, "add-password");
    app.type_text(cx, password);
    app.click(cx, "add-continue");
}

fn found_exchange() -> AccountServer {
    AccountServer::Exchange {
        url: "https://mail.empresa.com/EWS/Exchange.asmx".into(),
        username: "ana".into(),
    }
}

#[gpui_kit::test]
fn continuing_should_list_the_configuration_found(cx: &mut TestAppContext) {
    let app = common::open(cx);

    set_up(
        &app,
        cx,
        "ana@empresa.com",
        common::PASSWORD,
        Ok(vec![found_exchange()]),
    );

    assert_eq!(app.label(cx, "add-choice-0").as_deref(), Some("Exchange"));
}

#[gpui_kit::test]
fn an_imap_configuration_should_read_as_its_servers(cx: &mut TestAppContext) {
    let app = common::open(cx);

    set_up(&app, cx, "ana@exemplo.com", common::PASSWORD, Ok(vec![imap()]));

    assert_eq!(
        app.label(cx, "add-choice-0").as_deref(),
        Some("IMAP — imap.exemplo.com:993 SSL/TLS · SMTP smtp.exemplo.com:465 SSL/TLS")
    );
}

#[gpui_kit::test]
fn done_should_add_the_account_named_after_its_address(cx: &mut TestAppContext) {
    let app = common::open(cx);
    set_up(
        &app,
        cx,
        "ana@empresa.com",
        common::PASSWORD,
        Ok(vec![found_exchange()]),
    );

    app.click(cx, "add-done");

    let account = kept(&app, 1);
    assert_eq!(
        (account.name, account.full_name, account.email, account.server),
        (
            "ana@empresa.com".to_owned(),
            "Ana Souza".to_owned(),
            "ana@empresa.com".to_owned(),
            found_exchange()
        )
    );
}

#[gpui_kit::test]
fn done_should_sign_in_with_the_password_typed(cx: &mut TestAppContext) {
    let app = common::open(cx);
    set_up(
        &app,
        cx,
        "ana@empresa.com",
        common::PASSWORD,
        Ok(vec![found_exchange()]),
    );

    app.click(cx, "add-done");

    assert_eq!(
        app.accounts.passwords.lock().expect("the lock").clone(),
        [(1, common::PASSWORD.to_owned())]
    );
}

#[gpui_kit::test]
fn an_added_account_should_open_its_page(cx: &mut TestAppContext) {
    let app = common::open(cx);
    set_up(
        &app,
        cx,
        "ana@empresa.com",
        common::PASSWORD,
        Ok(vec![found_exchange()]),
    );

    app.click(cx, "add-done");

    assert_eq!(
        app.label(cx, "settings-title").as_deref(),
        Some("Configurações da conta - ana@empresa.com")
    );
}

#[gpui_kit::test]
fn the_second_configuration_should_be_added_when_chosen(cx: &mut TestAppContext) {
    let app = common::open(cx);
    set_up(
        &app,
        cx,
        "ana@exemplo.com",
        common::PASSWORD,
        Ok(vec![found_exchange(), imap()]),
    );
    app.click(cx, "add-choice-1");

    app.click(cx, "add-done");

    assert_eq!(kept(&app, 1).server, imap());
}

#[gpui_kit::test]
fn a_refused_password_should_say_why(cx: &mut TestAppContext) {
    let app = common::open(cx);
    set_up(&app, cx, "ana@empresa.com", "errada", Ok(vec![found_exchange()]));

    app.click(cx, "add-done");

    assert_eq!(
        app.label(cx, "add-note").as_deref(),
        Some("o servidor recusou o usuário ou a senha")
    );
}

#[gpui_kit::test]
fn a_refused_password_should_keep_what_was_typed(cx: &mut TestAppContext) {
    let app = common::open(cx);
    set_up(&app, cx, "ana@empresa.com", "errada", Ok(vec![found_exchange()]));

    app.click(cx, "add-done");

    assert_eq!(
        (app.value(cx, "add-email"), app.accounts.list().len()),
        (Some("ana@empresa.com".to_owned()), 0)
    );
}

#[gpui_kit::test]
fn a_failed_lookup_should_say_why(cx: &mut TestAppContext) {
    let app = common::open(cx);

    set_up(
        &app,
        cx,
        "ana@exemplo.com",
        common::PASSWORD,
        Err("nenhum servidor de e-mail encontrado".into()),
    );

    assert_eq!(
        app.label(cx, "add-note").as_deref(),
        Some("nenhum servidor de e-mail encontrado")
    );
}

#[gpui_kit::test]
fn a_manual_imap_configuration_should_be_added(cx: &mut TestAppContext) {
    let app = common::open(cx);
    set_up(
        &app,
        cx,
        "ana@exemplo.com",
        common::PASSWORD,
        Err("nenhum servidor de e-mail encontrado".into()),
    );
    app.click(cx, "add-manual");
    app.click(cx, "add-in-host");
    app.type_text(cx, "imap.exemplo.com");
    app.click(cx, "add-out-host");
    app.type_text(cx, "smtp.exemplo.com");

    app.click(cx, "add-done");

    assert_eq!(kept(&app, 1).server, imap());
}

#[gpui_kit::test]
fn a_manual_exchange_configuration_should_be_added(cx: &mut TestAppContext) {
    let app = common::open(cx);
    set_up(
        &app,
        cx,
        "ana@empresa.com",
        common::PASSWORD,
        Err("nenhum servidor de e-mail encontrado".into()),
    );
    app.click(cx, "add-manual");
    app.click(cx, "add-kind-exchange");
    app.click(cx, "add-url");
    app.type_text(cx, "https://mail.empresa.com/EWS/Exchange.asmx");
    app.click(cx, "add-user");
    app.type_text(cx, "ana");

    app.click(cx, "add-done");

    assert_eq!(kept(&app, 1).server, found_exchange());
}

#[gpui_kit::test]
fn manual_configuration_should_start_from_the_one_chosen(cx: &mut TestAppContext) {
    let app = common::open(cx);
    set_up(&app, cx, "ana@exemplo.com", common::PASSWORD, Ok(vec![imap()]));

    app.click(cx, "add-manual");

    assert_eq!(app.value(cx, "add-out-host").as_deref(), Some("smtp.exemplo.com"));
}

#[gpui_kit::test]
fn a_google_configuration_should_offer_googles_sign_in(cx: &mut TestAppContext) {
    let app = common::open(cx);

    set_up(&app, cx, "ana@gmail.com", "", Ok(vec![AccountServer::Google]));

    assert!(app.shows(cx, "add-google") && !app.shows(cx, "add-done"));
}

#[gpui_kit::test]
fn googles_sign_in_should_start_for_a_new_account(cx: &mut TestAppContext) {
    let app = common::open(cx);
    set_up(&app, cx, "ana@gmail.com", "", Ok(vec![AccountServer::Google]));

    app.click(cx, "add-google");

    assert_eq!(
        app.accounts.begun.lock().expect("the lock").clone(),
        Some(("ana@gmail.com".into(), "Ana Souza".into(), "ana@gmail.com".into(), None))
    );
}

#[gpui_kit::test]
fn googles_sign_in_should_wait_for_the_browser(cx: &mut TestAppContext) {
    let app = common::open(cx);
    set_up(&app, cx, "ana@gmail.com", "", Ok(vec![AccountServer::Google]));

    app.click(cx, "add-google");

    assert_eq!(
        app.label(cx, "add-note").as_deref(),
        Some("Aguardando o login no navegador…")
    );
}

#[gpui_kit::test]
fn finishing_googles_sign_in_should_open_the_new_account(cx: &mut TestAppContext) {
    let app = common::open(cx);
    set_up(&app, cx, "ana@gmail.com", "", Ok(vec![AccountServer::Google]));
    app.click(cx, "add-google");

    app.finish_google(cx, "ana@gmail.com");

    assert_eq!(
        app.label(cx, "settings-title").as_deref(),
        Some("Configurações da conta - ana@gmail.com")
    );
}

#[gpui_kit::test]
fn cancelling_googles_sign_in_should_say_so(cx: &mut TestAppContext) {
    let app = common::open(cx);
    set_up(&app, cx, "ana@gmail.com", "", Ok(vec![AccountServer::Google]));
    app.click(cx, "add-google");

    app.click(cx, "add-cancel");

    assert_eq!(
        app.label(cx, "add-note").as_deref(),
        Some("o login com o Google foi cancelado")
    );
}

// The app's settings.

#[gpui_kit::test]
fn turning_off_auto_read_should_leave_an_opened_message_unread(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "rail-settings");
    app.click(cx, "settings-auto-read");
    app.press(cx, "escape");

    app.click(cx, "message-2");

    assert!(unread(&app, "2"));
}

#[gpui_kit::test]
fn turning_off_the_send_question_should_reach_the_window(cx: &mut TestAppContext) {
    let app = common::open_with(cx, Prefs::default());
    app.click(cx, "rail-settings");

    app.click(cx, "settings-confirm-send");

    assert!(!app.prefs(cx).confirm_send);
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

#[gpui_kit::test]
fn a_moved_account_should_be_read_again_off_the_ui_thread(cx: &mut TestAppContext) {
    let (app, watched) = common::open_watched(cx, Vec::new());
    keep(&app, "Trabalho", "ana@empresa.com", exchange());
    keep(&app, "Pessoal", "ana@exemplo.com", imap());
    open_page(&app, cx, "settings-account-1");

    app.act_watched(cx, &watched, |window, cx| {
        gpui_kit::test::TestWindowExt::click(window, "account-down", cx);
    });

    assert_eq!(watched.on_ui(), Vec::<&str>::new());
}

#[gpui_kit::test]
fn unchecking_keep_in_tray_should_save_it(cx: &mut TestAppContext) {
    let app = common::open_with(cx, Prefs::default());
    app.click(cx, "rail-settings");

    app.click(cx, "settings-keep-in-tray");

    assert!(!app.prefs(cx).desktop.keep_in_tray);
}

#[gpui_kit::test]
fn checking_start_at_login_should_save_it(cx: &mut TestAppContext) {
    let app = common::open_with(cx, Prefs::default());
    app.click(cx, "rail-settings");

    app.click(cx, "settings-start-at-login");

    assert!(app.prefs(cx).desktop.start_at_login);
}

#[gpui_kit::test]
fn choosing_to_be_asked_about_updates_should_turn_automatic_updates_off(cx: &mut TestAppContext) {
    let app = common::open_with(cx, Prefs::default());
    app.click(cx, "rail-settings");

    app.click(cx, "settings-update-ask");

    assert_eq!(app.prefs(cx).updates, Updates::Ask);
}

/// The settings open on Agentes, with Claude Code holding the plugin, Codex found without it and no Antigravity.
fn on_agents(cx: &mut TestAppContext) -> common::Harness {
    let app = common::open_with(cx, Prefs::default());
    *app.accounts.agents.lock().expect("the lock") = vec![
        Seen {
            agent: Agent::Claude,
            found: true,
            plugin: Some("0.1.0".into()),
        },
        Seen {
            agent: Agent::Codex,
            found: true,
            plugin: None,
        },
        Seen {
            agent: Agent::Antigravity,
            found: false,
            plugin: None,
        },
    ];
    *app.accounts.activity.lock().expect("the lock") = (
        vec![("busca".into(), 3), ("movida".into(), 14)],
        vec![Activity {
            at: 0,
            kind: "busca".into(),
            count: 1,
            line: "buscar fatura".into(),
        }],
    );
    app.click(cx, "rail-settings");
    app.click(cx, "settings-agents");
    app
}

fn states(app: &common::Harness, cx: &mut TestAppContext) -> [Option<String>; 3] {
    ["claude", "codex", "antigravity"].map(|agent| app.label(cx, &format!("agent-{agent}-state")))
}

#[gpui_kit::test]
fn the_agents_page_should_say_which_agents_have_the_plugin(cx: &mut TestAppContext) {
    let app = on_agents(cx);

    assert_eq!(
        states(&app, cx),
        [
            Some("Conectado".into()),
            Some("Encontrado".into()),
            Some("Não encontrado nesta máquina".into())
        ]
    );
}

#[gpui_kit::test]
fn installing_the_plugin_should_connect_the_agent(cx: &mut TestAppContext) {
    let app = on_agents(cx);

    app.click(cx, "agent-codex-install");

    assert_eq!(app.label(cx, "agent-codex-state").as_deref(), Some("Conectado"));
}

#[gpui_kit::test]
fn removing_the_plugin_should_leave_the_agent_found(cx: &mut TestAppContext) {
    let app = on_agents(cx);

    app.click(cx, "agent-claude-remove");

    assert_eq!(app.label(cx, "agent-claude-state").as_deref(), Some("Encontrado"));
}

#[gpui_kit::test]
fn copying_the_other_agents_command_should_put_it_on_the_clipboard(cx: &mut TestAppContext) {
    let app = on_agents(cx);

    app.click(cx, "agent-other-copy");

    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()).as_deref(),
        Some(pmail_app::agents::OTHER)
    );
}

#[gpui_kit::test]
fn letting_agents_send_should_save_it(cx: &mut TestAppContext) {
    let app = on_agents(cx);

    app.click(cx, "settings-agents-send");

    assert!(app.prefs(cx).agents.send);
}

#[gpui_kit::test]
fn keeping_agents_from_moving_mail_should_save_it(cx: &mut TestAppContext) {
    let app = on_agents(cx);

    app.click(cx, "settings-agents-move");

    assert!(!app.prefs(cx).agents.move_delete);
}

#[gpui_kit::test]
fn picking_codex_for_the_assistant_should_save_it(cx: &mut TestAppContext) {
    let app = on_agents(cx);

    app.click(cx, "settings-assistant");
    app.click(cx, "settings-assistant-codex");

    assert_eq!(app.prefs(cx).agents.assistant, Agent::Codex);
}

#[gpui_kit::test]
fn the_agents_page_should_say_what_agents_did_today(cx: &mut TestAppContext) {
    let app = on_agents(cx);

    assert_eq!(
        app.label(cx, "agents-today").as_deref(),
        Some("Hoje: 3 buscas, 14 mensagens movidas")
    );
}

#[gpui_kit::test]
fn the_history_should_list_the_commands_agents_ran(cx: &mut TestAppContext) {
    let app = on_agents(cx);

    app.click(cx, "agents-history");

    assert!(
        app.label(cx, "agents-history-0")
            .is_some_and(|line| line.contains("buscar fatura")),
        "{:?}",
        app.label(cx, "agents-history-0")
    );
}

#[gpui_kit::test]
fn letting_agents_administer_should_save_it(cx: &mut TestAppContext) {
    let app = on_agents(cx);

    app.click(cx, "settings-agents-admin");

    assert!(app.prefs(cx).agents.admin);
}

// Administração do Exchange.

#[gpui_kit::test]
fn only_an_exchange_account_should_have_an_administration_page(cx: &mut TestAppContext) {
    let app = with_accounts(cx);

    app.click(cx, "rail-settings");

    assert_eq!(
        (app.shows(cx, "settings-admin-1"), app.shows(cx, "settings-admin-2")),
        (true, false)
    );
}

#[gpui_kit::test]
fn detectar_should_show_a_certificate_the_system_does_not_trust(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-admin-1");

    retype(&app, cx, "admin-settings-controller", "10.0.0.10");
    app.click(cx, "admin-settings-detect");

    assert_eq!(
        app.label(cx, "admin-settings-fingerprint").as_deref(),
        Some(pmail_app::organization::SAMPLE_PIN)
    );
}

#[gpui_kit::test]
fn trusting_the_certificate_should_fill_in_the_organization(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-admin-1");
    retype(&app, cx, "admin-settings-controller", "10.0.0.10");
    app.click(cx, "admin-settings-detect");

    app.click(cx, "admin-settings-trust");

    assert_eq!(
        (
            app.value(cx, "admin-settings-domain"),
            app.label(cx, "admin-settings-pin")
        ),
        (
            Some("exemplo.local".to_owned()),
            Some(pmail_app::organization::SAMPLE_PIN.to_owned())
        )
    );
}

#[gpui_kit::test]
fn saving_the_administration_should_add_it_to_the_rail(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-admin-1");
    retype(&app, cx, "admin-settings-controller", "10.0.0.10");
    app.click(cx, "admin-settings-detect");
    app.click(cx, "admin-settings-trust");

    app.click(cx, "admin-settings-save");
    app.click(cx, "settings-close");

    assert_eq!(
        (
            app.organizations.administered().first().map(|(id, _)| *id),
            app.shows(cx, "rail-admin")
        ),
        (Some(1), true)
    );
}

#[gpui_kit::test]
fn saving_without_the_organization_should_say_what_is_missing(cx: &mut TestAppContext) {
    let app = with_accounts(cx);
    open_page(&app, cx, "settings-admin-1");

    app.click(cx, "admin-settings-save");

    assert_eq!(
        app.label(cx, "admin-settings-note").as_deref(),
        Some("Preencha o controlador, o domínio, o servidor e o endereço do PowerShell, ou use Detectar.")
    );
}
