//! Adding a Google account as Thunderbird adds one: the name and address, the settings it finds for Gmail, then
//! Google's own sign-in in the browser; and the account's server page, where it is removed.

mod common;

use std::sync::Arc;

use chrono::NaiveDateTime;
use gpui_kit::TestAppContext;
use pmail_app::source::{Accounts as _, Act, Draft, Event, Failure, Folder, Listing, Mailbox, NewEvent, Place, Sample};

/// Opens "Adicionar conta de email" and types the name and address.
fn add(app: &common::Harness, cx: &mut TestAppContext, address: &str) {
    app.click(cx, "account-edit");
    app.click(cx, "settings-add-account");
    app.click(cx, "add-name");
    app.type_text(cx, "Ana Souza");
    app.click(cx, "add-email");
    app.type_text(cx, address);
}

/// Adds `ana@gmail.com` up to Google's sign-in in the browser.
fn sign_in(app: &common::Harness, cx: &mut TestAppContext) {
    add(app, cx, "ana@gmail.com");
    app.click(cx, "add-continue");
    app.click(cx, "add-done");
}

#[gpui_kit::test]
fn adding_an_account_should_ask_for_the_name_and_address(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "account-edit");

    app.click(cx, "settings-add-account");

    assert_eq!(
        (
            app.label(cx, "settings-title").as_deref(),
            app.shows(cx, "add-name"),
            app.shows(cx, "add-email")
        ),
        (Some("Configurar uma conta de email existente"), true, true)
    );
}

#[gpui_kit::test]
fn a_gmail_address_should_find_googles_settings(cx: &mut TestAppContext) {
    let app = common::open(cx);
    add(&app, cx, "ana@gmail.com");

    app.click(cx, "add-continue");

    assert_eq!(
        (
            app.label(cx, "add-found").as_deref(),
            app.label(cx, "add-incoming").as_deref()
        ),
        (
            Some("Configuração encontrada no provedor de email"),
            Some("IMAP imap.gmail.com 993 SSL/TLS OAuth2")
        )
    );
}

#[gpui_kit::test]
fn another_address_should_say_its_settings_were_not_found(cx: &mut TestAppContext) {
    let app = common::open(cx);
    add(&app, cx, "ana@empresa.com");

    app.click(cx, "add-continue");

    assert!(
        app.label(cx, "add-note")
            .is_some_and(|note| note.starts_with("O PMail não encontrou a configuração de empresa.com"))
    );
}

#[gpui_kit::test]
fn a_second_google_address_should_ask_to_remove_the_first(cx: &mut TestAppContext) {
    let app = common::open(cx);
    *app.accounts.google.lock().expect("the lock") = Some("ana@gmail.com".into());
    add(&app, cx, "bia@gmail.com");

    app.click(cx, "add-continue");

    assert_eq!(
        (
            app.shows(cx, "add-done"),
            app.label(cx, "add-note")
                .is_some_and(|note| note.starts_with("O PMail guarda uma conta Google por vez"))
        ),
        (false, true)
    );
}

#[gpui_kit::test]
fn the_same_google_address_can_sign_in_again(cx: &mut TestAppContext) {
    let app = common::open(cx);
    *app.accounts.google.lock().expect("the lock") = Some("ana@gmail.com".into());
    add(&app, cx, "Ana@Gmail.com");

    app.click(cx, "add-continue");

    assert!(app.shows(cx, "add-done"));
}

#[gpui_kit::test]
fn done_should_open_googles_sign_in_in_the_browser(cx: &mut TestAppContext) {
    let app = common::open(cx);

    sign_in(&app, cx);

    assert_eq!(
        (cx.opened_url(), app.accounts.begun.lock().expect("the lock").clone()),
        (
            Some(common::google_url("ana@gmail.com")),
            Some(("Ana Souza".to_owned(), "ana@gmail.com".to_owned()))
        )
    );
}

#[gpui_kit::test]
fn the_sign_in_should_say_it_waits_for_the_browser(cx: &mut TestAppContext) {
    let app = common::open(cx);

    sign_in(&app, cx);

    assert_eq!(
        app.label(cx, "add-note").as_deref(),
        Some("Aguardando o login no navegador…")
    );
}

#[gpui_kit::test]
fn cancelling_should_stop_waiting_for_the_browser(cx: &mut TestAppContext) {
    let app = common::open(cx);
    sign_in(&app, cx);

    app.click(cx, "add-cancel");

    assert_eq!(
        app.label(cx, "add-note").as_deref(),
        Some("o login com o Google foi cancelado")
    );
}

#[gpui_kit::test]
fn a_finished_sign_in_should_list_the_account(cx: &mut TestAppContext) {
    let app = common::open(cx);
    sign_in(&app, cx);

    app.finish_google(cx, "ana@gmail.com");

    assert_eq!(app.label(cx, "settings-google").as_deref(), Some("ana@gmail.com"));
}

#[gpui_kit::test]
fn a_finished_sign_in_should_read_mail_from_the_accounts_it_opened(cx: &mut TestAppContext) {
    let app = common::open(cx);
    sign_in(&app, cx);
    app.finish_google(cx, "ana@gmail.com");
    app.press(cx, "escape");
    app.click(cx, "message-1");

    app.press(cx, "a");

    assert_eq!(
        (
            app.accounts.opens.list(&Place::Archive, 50).map(|l| l.messages.len()),
            app.stored(&Place::Archive).len()
        ),
        (Ok(1), 0)
    );
}

#[gpui_kit::test]
fn the_google_account_should_show_its_servers(cx: &mut TestAppContext) {
    let app = common::open(cx);
    *app.accounts.google.lock().expect("the lock") = Some("ana@gmail.com".into());
    app.click(cx, "account-edit");

    app.click(cx, "settings-google");

    assert_eq!(
        (
            app.label(cx, "google-incoming").as_deref(),
            app.label(cx, "google-outgoing").as_deref()
        ),
        (Some("imap.gmail.com"), Some("smtp.gmail.com"))
    );
}

#[gpui_kit::test]
fn removing_the_google_account_should_forget_it(cx: &mut TestAppContext) {
    let app = common::open(cx);
    *app.accounts.google.lock().expect("the lock") = Some("ana@gmail.com".into());
    app.click(cx, "account-edit");
    app.click(cx, "settings-google");

    app.click(cx, "google-remove");

    assert_eq!((app.accounts.google(), app.shows(cx, "settings-google")), (None, false));
}

/// The sample read as two real accounts, the work one first.
struct TwoAccounts(Arc<Sample>);

impl Mailbox for TwoAccounts {
    fn accounts(&self) -> Vec<String> {
        vec!["eu@empresa.com".into(), "ana@gmail.com".into()]
    }
    fn live(&self) -> bool {
        true
    }
    fn folders(&self) -> Result<Vec<Folder>, Failure> {
        self.0.folders()
    }
    fn list(&self, place: &Place, limit: u32) -> Result<Listing, Failure> {
        self.0.list(place, limit)
    }
    fn body(&self, id: &str) -> Result<String, Failure> {
        self.0.body(id)
    }
    fn attachment(&self, id: &str) -> Result<Vec<u8>, Failure> {
        self.0.attachment(id)
    }
    fn act(&self, act: &Act, ids: &[String]) -> Result<Vec<String>, Failure> {
        self.0.act(act, ids)
    }
    fn send(&self, draft: &Draft) -> Result<(), Failure> {
        self.0.send(draft)
    }
    fn events(&self, from: NaiveDateTime, to: NaiveDateTime) -> Result<Vec<Event>, Failure> {
        self.0.events(from, to)
    }
    fn create_event(&self, event: &NewEvent) -> Result<String, Failure> {
        self.0.create_event(event)
    }
    fn delete_event(&self, id: &str) -> Result<(), Failure> {
        self.0.delete_event(id)
    }
    fn folder_new(&self, parent: Option<&str>, name: &str) -> Result<String, Failure> {
        self.0.folder_new(parent, name)
    }
    fn folder_rename(&self, id: &str, name: &str) -> Result<(), Failure> {
        self.0.folder_rename(id, name)
    }
    fn folder_delete(&self, id: &str) -> Result<(), Failure> {
        self.0.folder_delete(id)
    }
}

#[gpui_kit::test]
fn the_account_name_set_should_name_only_the_first_account(cx: &mut TestAppContext) {
    let sample = Arc::new(Sample::new(common::today()));
    let app = common::open_over(cx, Arc::new(TwoAccounts(sample.clone())), sample);
    app.click(cx, "account-edit");
    app.click(cx, "settings-name");
    app.type_text(cx, "Empresa");
    app.press(cx, "escape");

    assert_eq!(
        (
            app.label(cx, "box-account-eu@empresa.com").as_deref(),
            app.label(cx, "box-account-ana@gmail.com").as_deref()
        ),
        (Some("Empresa"), Some("ana@gmail.com"))
    );
}
