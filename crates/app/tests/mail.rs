//! Reading and filing mail: the list, the reader's toolbar, the keyboard and the sidebar.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::NaiveDateTime;
use gpui_kit::TestAppContext;
use pmail_app::source::{
    Act, Draft, Event, Failure, Filter, Folder, Listing, Mailbox, NewEvent, NewFilter, Place, Sample,
};
use pmail_app::update::{Ask, Banner, Stage};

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

/// The sample, but every message has the same body (or fails to load it the same way), and each ask is counted.
struct FixedBodies {
    sample: Arc<Sample>,
    body: Result<String, Failure>,
    asked: AtomicUsize,
}

impl FixedBodies {
    fn new(sample: Arc<Sample>, body: Result<String, Failure>) -> Self {
        Self {
            sample,
            body,
            asked: AtomicUsize::new(0),
        }
    }
}

impl Mailbox for FixedBodies {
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
        self.body.clone()
    }
    fn attachment(&self, id: &str) -> Result<Vec<u8>, Failure> {
        self.sample.attachment(id)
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
    fn filters(&self, account: &str) -> Result<Vec<Filter>, Failure> {
        self.sample.filters(account)
    }
    fn filter_new(&self, new: &NewFilter) -> Result<String, Failure> {
        self.sample.filter_new(new)
    }
    fn filter_delete(&self, id: &str, drop_outlook: bool) -> Result<(), Failure> {
        self.sample.filter_delete(id, drop_outlook)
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
    let broken = Arc::new(FixedBodies::new(sample.clone(), Err("rede fora".into())));
    let app = common::open_over(cx, broken.clone(), sample);
    app.click(cx, "message-1");

    for _ in 0..3 {
        app.act(cx, |_, _| ());
    }

    assert_eq!(broken.asked.load(Ordering::SeqCst), 1);
}

#[gpui_kit::test]
fn a_link_in_a_body_should_open_in_the_browser(cx: &mut TestAppContext) {
    let sample = Arc::new(Sample::new(common::today()));
    let body = "<body style=\"margin:0\"><a href=\"https://exemplo.com/fatura\" \
                style=\"display:block;width:120px;height:30px\">Veja a fatura</a></body>";
    let app = common::open_over(cx, Arc::new(FixedBodies::new(sample.clone(), Ok(body.into()))), sample);
    app.click(cx, "message-1");

    app.click(cx, "body-link-0");

    assert_eq!(cx.opened_url().as_deref(), Some("https://exemplo.com/fatura"));
}

#[gpui_kit::test]
fn a_word_double_clicked_in_a_body_should_copy_with_ctrl_c(cx: &mut TestAppContext) {
    let sample = Arc::new(Sample::new(common::today()));
    let body = "<body style=\"margin:0;font-size:16px;line-height:20px\"><p style=\"margin:0\">Bom dia</p></body>";
    let app = common::open_over(cx, Arc::new(FixedBodies::new(sample.clone(), Ok(body.into()))), sample);
    app.click(cx, "message-1");

    app.double_click(cx, "body-page");
    app.press(cx, "ctrl-c");

    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()).as_deref(),
        Some("dia")
    );
}

#[gpui_kit::test]
fn ctrl_a_should_select_the_whole_body_to_copy(cx: &mut TestAppContext) {
    let sample = Arc::new(Sample::new(common::today()));
    let body = "<body style=\"margin:0;font-size:16px;line-height:20px\"><p style=\"margin:0\">Bom dia</p>\
                <p style=\"margin:0\">mundo</p></body>";
    let app = common::open_over(cx, Arc::new(FixedBodies::new(sample.clone(), Ok(body.into()))), sample);
    app.click(cx, "message-1");

    app.press(cx, "ctrl-a");
    app.press(cx, "ctrl-c");

    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()).as_deref(),
        Some("Bom dia\nmundo")
    );
}

#[gpui_kit::test]
fn an_attachment_should_open_with_the_system(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-1");

    app.click(cx, "attachment");

    let opened = cx.opened_path().expect("the attachment opened");
    let written = std::fs::read_to_string(&opened).ok();
    // The test's files folder, above the attachment's own.
    if let Some(folder) = opened.parent().and_then(std::path::Path::parent) {
        let _ = std::fs::remove_dir_all(folder);
    }
    assert_eq!(
        (opened.file_name().and_then(|n| n.to_str()), written.as_deref()),
        (
            Some("Contrato-revisado-v3.pdf"),
            Some("Anexo de exemplo: Contrato-revisado-v3.pdf")
        )
    );
}

#[gpui_kit::test]
fn a_sent_message_should_say_it_went_from_you(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.press(cx, "ctrl-n");
    app.type_text(cx, "bia@example.com");
    app.click(cx, "compose-send");
    app.click(cx, "box-sent");
    let sent = app.stored_ids(&Place::Sent);

    app.click(cx, &format!("message-{}", sent[0]));

    let who = app.label(cx, "head-who").unwrap_or_default();
    assert!(who.starts_with("De: você"), "{who}");
}

#[gpui_kit::test]
fn a_received_message_should_say_it_came_to_you(cx: &mut TestAppContext) {
    let app = common::open(cx);

    app.click(cx, "message-1");

    let who = app.label(cx, "head-who").unwrap_or_default();
    assert!(who.starts_with("Para: você"), "{who}");
}

#[gpui_kit::test]
fn opening_the_window_should_read_the_accounts_off_the_ui_thread(cx: &mut TestAppContext) {
    let (_app, watched) = common::open_watched(cx, Vec::new());

    assert_eq!(watched.on_ui(), Vec::<&str>::new());
}

#[gpui_kit::test]
fn revealing_a_message_from_another_folder_should_open_it_in_the_inbox(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "box-archive");

    app.view.update(cx, |view, cx| view.reveal(3, cx));
    cx.run_until_parked();

    assert_eq!(app.selected(cx).as_deref(), Some("3"));
}

/// The window over the sample, told by the app that an update is at `stage`; the asks its buttons send come out of
/// the receiver.
fn with_update(cx: &mut TestAppContext, stage: Stage) -> (common::Harness, async_channel::Receiver<Ask>) {
    let app = common::open(cx);
    let (asks, heard) = async_channel::unbounded();
    cx.update(|cx| {
        let mut banner = Banner::new(asks);
        banner.stage = Some(stage);
        cx.set_global(banner);
    });
    cx.run_until_parked();
    (app, heard)
}

#[gpui_kit::test]
fn an_installed_update_should_offer_a_restart(cx: &mut TestAppContext) {
    let (app, heard) = with_update(cx, Stage::Ready("0.1.0.9".into()));

    app.click(cx, "update-restart");

    assert_eq!(heard.try_recv().ok(), Some(Ask::Restart));
}

#[gpui_kit::test]
fn an_update_left_to_the_person_should_offer_to_install_it(cx: &mut TestAppContext) {
    let (app, heard) = with_update(
        cx,
        Stage::Available {
            version: "0.1.0.9".into(),
            installable: true,
        },
    );

    app.click(cx, "update-install");

    assert_eq!(heard.try_recv().ok(), Some(Ask::Install));
}

#[gpui_kit::test]
fn the_window_should_say_which_version_is_ready(cx: &mut TestAppContext) {
    let (app, _heard) = with_update(cx, Stage::Ready("0.1.0.9".into()));

    assert_eq!(
        app.label(cx, "update-banner").as_deref(),
        Some("PMail 0.1.0.9 instalado")
    );
}
