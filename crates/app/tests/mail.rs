//! Reading and filing mail: the list, the reader's toolbar, the keyboard and the sidebar.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::NaiveDateTime;
use gpui_kit::TestAppContext;
use pmail_app::source::{Act, Draft, Event, Failure, Folder, Listing, Mailbox, NewEvent, Place, Sample};

#[gpui_kit::test]
fn clicking_a_message_should_open_it_in_the_reader(cx: &mut TestAppContext) {
    let app = common::open(cx);

    app.click(cx, "message-2");

    assert_eq!(
        app.label(cx, "reader-subject").as_deref(),
        Some("Reunião de sexta mudou para 15h")
    );
}

#[gpui_kit::test]
fn opening_an_unread_message_should_mark_it_read(cx: &mut TestAppContext) {
    let app = common::open(cx);

    app.click(cx, "message-2");

    let stored = app
        .stored(&Place::Inbox)
        .into_iter()
        .find(|m| m.id == "2")
        .expect("message 2 stays in the inbox");
    assert!(!stored.unread);
}

#[gpui_kit::test]
fn archiving_should_move_the_open_message_to_the_archive(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");

    app.click(cx, "act-archive");

    assert_eq!(app.stored_ids(&Place::Archive), ["1"]);
}

#[gpui_kit::test]
fn archiving_should_leave_the_message_out_of_the_inbox(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");

    app.click(cx, "act-archive");

    assert!(!app.stored_ids(&Place::Inbox).contains(&"1".to_owned()));
}

#[gpui_kit::test]
fn archiving_should_open_the_next_message(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");

    app.click(cx, "act-archive");

    assert_eq!(app.selected(cx).as_deref(), Some("2"));
}

#[gpui_kit::test]
fn the_archive_should_list_what_was_archived(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");
    app.click(cx, "act-archive");

    app.click(cx, "box-archive");

    assert!(app.shows(cx, "message-1"));
}

#[gpui_kit::test]
fn the_delete_key_should_move_the_open_message_to_the_trash(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");

    app.press(cx, "delete");

    assert_eq!(app.stored_ids(&Place::Trash), ["1"]);
}

#[gpui_kit::test]
fn a_message_in_the_trash_should_go_back_to_the_inbox(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");
    app.press(cx, "delete");
    app.click(cx, "box-trash");
    app.click(cx, "message-1");

    app.click(cx, "act-archive");

    assert!(app.stored_ids(&Place::Inbox).contains(&"1".to_owned()));
}

#[gpui_kit::test]
fn flagging_should_list_the_message_under_flagged(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");

    app.click(cx, "act-flag");

    assert!(app.stored_ids(&Place::Flagged).contains(&"1".to_owned()));
}

#[gpui_kit::test]
fn the_s_key_should_flag_the_open_message(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");

    app.press(cx, "s");

    assert!(app.stored_ids(&Place::Flagged).contains(&"1".to_owned()));
}

#[gpui_kit::test]
fn the_m_key_should_mark_the_open_message_unread(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-2");

    app.press(cx, "m");

    let stored = app
        .stored(&Place::Inbox)
        .into_iter()
        .find(|m| m.id == "2")
        .expect("message 2 stays in the inbox");
    assert!(stored.unread);
}

#[gpui_kit::test]
fn the_f_key_should_open_the_next_message(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");

    app.press(cx, "f");

    assert_eq!(app.selected(cx).as_deref(), Some("2"));
}

#[gpui_kit::test]
fn the_shopping_pill_should_show_shopping_mail(cx: &mut TestAppContext) {
    let app = common::open(cx);

    app.click(cx, "cat-shopping");

    assert!(app.shows(cx, "message-7"));
}

#[gpui_kit::test]
fn the_shopping_pill_should_hide_the_rest(cx: &mut TestAppContext) {
    let app = common::open(cx);

    app.click(cx, "cat-shopping");

    assert!(!app.shows(cx, "message-1"));
}

#[gpui_kit::test]
fn a_closed_group_should_hide_its_messages(cx: &mut TestAppContext) {
    let app = common::open(cx);

    assert!(!app.shows(cx, "message-9"));
}

#[gpui_kit::test]
fn opening_a_group_should_show_its_messages(cx: &mut TestAppContext) {
    let app = common::open(cx);

    app.click(cx, "group-notifications");

    assert!(app.shows(cx, "message-9"));
}

#[gpui_kit::test]
fn the_unread_filter_should_hide_read_mail(cx: &mut TestAppContext) {
    let app = common::open(cx);

    app.click(cx, "list-unread");

    assert!(!app.shows(cx, "message-1"));
}

#[gpui_kit::test]
fn the_unread_filter_should_keep_unread_mail(cx: &mut TestAppContext) {
    let app = common::open(cx);

    app.click(cx, "list-unread");

    assert!(app.shows(cx, "message-2"));
}

#[gpui_kit::test]
fn searching_should_find_a_subject_typed_without_accents(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.press(cx, "ctrl-k");

    app.type_text(cx, "reuniao");

    assert!(app.shows(cx, "message-2"));
}

#[gpui_kit::test]
fn searching_should_hide_what_does_not_match(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.press(cx, "ctrl-k");

    app.type_text(cx, "reuniao de sexta");

    assert!(!app.shows(cx, "message-1"));
}

#[gpui_kit::test]
fn typing_a_in_the_search_should_not_archive(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");
    app.press(cx, "ctrl-k");

    app.type_text(cx, "a");

    assert_eq!(app.stored_ids(&Place::Archive), Vec::<String>::new());
}

#[gpui_kit::test]
fn the_flagged_box_should_title_the_list(cx: &mut TestAppContext) {
    let app = common::open(cx);

    app.click(cx, "box-flagged");

    assert_eq!(app.label(cx, "list-title").as_deref(), Some("Sinalizados"));
}

#[gpui_kit::test]
fn the_flagged_box_should_list_flagged_mail(cx: &mut TestAppContext) {
    let app = common::open(cx);

    app.click(cx, "box-flagged");

    assert!(app.shows(cx, "message-15"));
}

#[gpui_kit::test]
fn archiving_should_say_so(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");

    app.click(cx, "act-archive");

    assert_eq!(app.toast(cx).as_deref(), Some("Mensagem arquivada"));
}

#[gpui_kit::test]
fn the_toast_should_leave_after_a_few_seconds(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");
    app.click(cx, "act-archive");

    cx.executor().advance_clock(std::time::Duration::from_secs(5));
    cx.run_until_parked();

    assert_eq!(app.toast(cx), None);
}

/// The sample, but every body fails to load, and each ask is counted.
struct BrokenBodies {
    sample: Arc<Sample>,
    asked: AtomicUsize,
}

impl Mailbox for BrokenBodies {
    fn accounts(&self) -> Vec<String> {
        self.sample.accounts()
    }
    fn live(&self) -> bool {
        false
    }
    fn folders(&self) -> Result<Vec<Folder>, Failure> {
        self.sample.folders()
    }
    fn list(&self, place: &Place, limit: u32) -> Result<Listing, Failure> {
        self.sample.list(place, limit)
    }
    fn body(&self, _: &str) -> Result<String, Failure> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Err("rede fora".into())
    }
    fn act(&self, act: &Act, ids: &[String]) -> Result<Vec<String>, Failure> {
        self.sample.act(act, ids)
    }
    fn send(&self, draft: &Draft) -> Result<(), Failure> {
        self.sample.send(draft)
    }
    fn events(&self, from: NaiveDateTime, to: NaiveDateTime) -> Result<Vec<Event>, Failure> {
        self.sample.events(from, to)
    }
    fn create_event(&self, event: &NewEvent) -> Result<String, Failure> {
        self.sample.create_event(event)
    }
    fn delete_event(&self, id: &str) -> Result<(), Failure> {
        self.sample.delete_event(id)
    }
    fn folder_new(&self, parent: Option<&str>, name: &str) -> Result<String, Failure> {
        self.sample.folder_new(parent, name)
    }
    fn folder_rename(&self, id: &str, name: &str) -> Result<(), Failure> {
        self.sample.folder_rename(id, name)
    }
    fn folder_delete(&self, id: &str) -> Result<(), Failure> {
        self.sample.folder_delete(id)
    }
}

#[gpui_kit::test]
fn a_body_that_fails_should_be_asked_for_once(cx: &mut TestAppContext) {
    let sample = Arc::new(Sample::new(common::today()));
    let broken = Arc::new(BrokenBodies {
        sample: sample.clone(),
        asked: AtomicUsize::new(0),
    });
    let app = common::open_over(cx, broken.clone(), sample);
    app.click(cx, "message-1");

    for _ in 0..3 {
        app.act(cx, |_, _| ());
    }

    assert_eq!(broken.asked.load(Ordering::SeqCst), 1);
}
