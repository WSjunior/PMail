//! The account's folders: creating, renaming and deleting them, moving mail into them, and the toast's "Desfazer".

mod common;

use std::sync::Arc;

use chrono::NaiveDateTime;
use gpui_kit::TestAppContext;
use pmail_app::source::{
    Act, Draft, Event, Failure, Filter, Folder, Listing, Mailbox, NewEvent, NewFilter, Place, Sample,
};

fn folder_names(app: &common::Harness) -> Vec<String> {
    app.mailbox
        .folders()
        .expect("the sample lists its folders")
        .into_iter()
        .filter(|f| !f.account)
        .map(|f| f.name)
        .collect()
}

/// Makes a top folder named `name` in the second account through the "+" its row shows on hover.
fn new_folder(app: &common::Harness, cx: &mut TestAppContext, name: &str) {
    app.hover(cx, "account-a2");
    app.click(cx, "account-new-folder-a2");
    app.type_text(cx, name);
    app.press(cx, "enter");
}

#[gpui_kit::test]
fn the_plus_should_create_a_folder(cx: &mut TestAppContext) {
    let app = common::open(cx);

    new_folder(&app, cx, "Projetos");

    assert_eq!(folder_names(&app), ["Projetos"]);
}

#[gpui_kit::test]
fn a_new_folder_should_show_in_the_sidebar(cx: &mut TestAppContext) {
    let app = common::open(cx);

    new_folder(&app, cx, "Projetos");

    assert!(app.shows(cx, "folder-folder-1"));
}

#[gpui_kit::test]
fn escape_should_give_up_a_new_folder(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.hover(cx, "account-a2");
    app.click(cx, "account-new-folder-a2");
    app.type_text(cx, "Projetos");

    app.press(cx, "escape");

    assert!(folder_names(&app).is_empty() && !app.shows(cx, "folder-name"));
}

#[gpui_kit::test]
fn a_subfolder_should_go_under_its_parent(cx: &mut TestAppContext) {
    let app = common::open(cx);
    new_folder(&app, cx, "Projetos");
    app.right_click(cx, "folder-folder-1");
    app.click(cx, "folder-new-sub");
    app.type_text(cx, "PMail");

    app.press(cx, "enter");

    let depths: Vec<(String, u32)> = app
        .mailbox
        .folders()
        .expect("the sample lists its folders")
        .into_iter()
        .filter(|f| !f.account)
        .map(|f| (f.name, f.depth))
        .collect();
    // An account's own folders sit one below its row.
    assert_eq!(depths, [("Projetos".to_owned(), 1), ("PMail".to_owned(), 2)]);
}

#[gpui_kit::test]
fn the_dots_of_a_hovered_folder_should_open_its_menu(cx: &mut TestAppContext) {
    let app = common::open(cx);
    new_folder(&app, cx, "Projetos");
    app.hover(cx, "folder-folder-1");

    app.click(cx, "folder-more-folder-1");

    assert!(app.shows(cx, "folder-rename"));
}

#[gpui_kit::test]
fn renaming_should_change_the_folder_name(cx: &mut TestAppContext) {
    let app = common::open(cx);
    new_folder(&app, cx, "Projetos");
    app.right_click(cx, "folder-folder-1");
    app.click(cx, "folder-rename");
    app.press(cx, "ctrl-a");
    app.type_text(cx, "Clientes");

    app.press(cx, "enter");

    assert_eq!(folder_names(&app), ["Clientes"]);
}

#[gpui_kit::test]
fn deleting_should_ask_first(cx: &mut TestAppContext) {
    let app = common::open(cx);
    new_folder(&app, cx, "Projetos");
    app.right_click(cx, "folder-folder-1");

    app.click(cx, "folder-delete");

    assert_eq!(folder_names(&app), ["Projetos"]);
}

#[gpui_kit::test]
fn confirming_should_delete_the_folder(cx: &mut TestAppContext) {
    let app = common::open(cx);
    new_folder(&app, cx, "Projetos");
    app.right_click(cx, "folder-folder-1");
    app.click(cx, "folder-delete");

    app.click(cx, "folder-delete-confirm");

    assert_eq!(folder_names(&app), Vec::<String>::new());
}

#[gpui_kit::test]
fn cancelling_should_keep_the_folder(cx: &mut TestAppContext) {
    let app = common::open(cx);
    new_folder(&app, cx, "Projetos");
    app.right_click(cx, "folder-folder-1");
    app.click(cx, "folder-delete");

    app.click(cx, "folder-delete-cancel");

    assert_eq!(folder_names(&app), ["Projetos"]);
}

#[gpui_kit::test]
fn moving_should_file_the_message_in_the_folder(cx: &mut TestAppContext) {
    let app = common::open(cx);
    new_folder(&app, cx, "Projetos");
    app.click(cx, "message-1");
    app.click(cx, "act-move");

    app.click(cx, "move-folder-1");

    assert_eq!(app.stored_ids(&Place::Folder("folder-1".into())), ["1"]);
}

#[gpui_kit::test]
fn moving_should_name_the_folder_in_the_toast(cx: &mut TestAppContext) {
    let app = common::open(cx);
    new_folder(&app, cx, "Projetos");
    app.click(cx, "message-1");
    app.click(cx, "act-move");

    app.click(cx, "move-folder-1");

    assert_eq!(app.toast(cx).as_deref(), Some("Movida para Projetos"));
}

#[gpui_kit::test]
fn undo_should_bring_an_archived_message_back(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");
    app.press(cx, "a");

    app.click(cx, "toast-undo");

    assert!(app.stored_ids(&Place::Inbox).contains(&"1".to_owned()));
}

#[gpui_kit::test]
fn undo_should_take_the_message_out_of_the_archive(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");
    app.press(cx, "a");

    app.click(cx, "toast-undo");

    assert_eq!(app.stored_ids(&Place::Archive), Vec::<String>::new());
}

/// The sample as an account set to "Remover imediatamente": what the window sends to the Trash is deleted for good.
struct DeletesForGood(Arc<Sample>);

impl Mailbox for DeletesForGood {
    fn accounts(&self) -> Vec<String> {
        self.0.accounts()
    }
    fn live(&self) -> bool {
        false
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
        match act {
            Act::Trash => self.0.act(&Act::Delete, ids),
            other => self.0.act(other, ids),
        }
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
    fn filters(&self, account: &str) -> Result<Vec<Filter>, Failure> {
        self.0.filters(account)
    }
    fn filter_new(&self, new: &NewFilter) -> Result<String, Failure> {
        self.0.filter_new(new)
    }
    fn filter_delete(&self, id: &str, drop_outlook: bool) -> Result<(), Failure> {
        self.0.filter_delete(id, drop_outlook)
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
fn a_message_deleted_at_once_should_offer_no_undo(cx: &mut TestAppContext) {
    let sample = Arc::new(Sample::new(common::today()));
    let app = common::open_over(cx, Arc::new(DeletesForGood(sample.clone())), sample);
    app.click(cx, "message-1");

    app.press(cx, "delete");

    assert!(!app.shows(cx, "toast-undo"));
}

#[gpui_kit::test]
fn undo_should_bring_a_message_archived_from_sent_back_to_sent(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.press(cx, "ctrl-n");
    app.type_text(cx, "bia@example.com");
    app.click(cx, "compose-send");
    app.click(cx, "box-sent");
    let sent = app.stored_ids(&Place::Sent);
    app.click(cx, &format!("message-{}", sent[0]));
    app.press(cx, "a");

    app.click(cx, "toast-undo");

    assert_eq!(app.stored_ids(&Place::Sent), sent);
}

#[gpui_kit::test]
fn deleting_the_parent_of_the_open_folder_should_go_back_to_the_inbox(cx: &mut TestAppContext) {
    let app = common::open(cx);
    new_folder(&app, cx, "Projetos");
    app.right_click(cx, "folder-folder-1");
    app.click(cx, "folder-new-sub");
    app.type_text(cx, "PMail");
    app.press(cx, "enter");
    app.click(cx, "folder-folder-2");
    app.right_click(cx, "folder-folder-1");
    app.click(cx, "folder-delete");

    app.click(cx, "folder-delete-confirm");

    assert_eq!(app.view.read_with(cx, |view, _| view.place().clone()), Place::Inbox);
}

#[gpui_kit::test]
fn a_blank_folder_name_should_keep_the_field_open(cx: &mut TestAppContext) {
    let app = common::open(cx);
    new_folder(&app, cx, "Projetos");
    app.right_click(cx, "folder-folder-1");
    app.click(cx, "folder-rename");
    app.press(cx, "ctrl-a");
    app.press(cx, "backspace");
    app.type_text(cx, " ");

    app.press(cx, "enter");

    assert!(app.shows(cx, "folder-name"));
}
