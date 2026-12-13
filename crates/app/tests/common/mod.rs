//! The window over the sample mailbox, on a fixed day, for the UI tests: each test opens its own and drives it as a
//! person would, by clicks, keys and typing, then checks the mailbox itself.

#![allow(dead_code, reason = "each test binary uses part of the harness")]

use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use gpui_kit::test::{ElementSnapshot, TestWindowExt as _};
use gpui_kit::{
    App, AppContext as _, Entity, Focusable as _, TestAppContext, Window, WindowHandle, base::Root, px, size,
};
use pmail_app::prefs::Prefs;
use pmail_app::source::{Accounts, Event, Failure, Mailbox, Place, Sample, Server, ServerForm};
use pmail_app::{MailWindow, Setup};
use pmail_core::Message;

/// A Sunday: the sample's events fall around it.
pub fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 13).expect("a real day")
}

/// The server the fake account file accepts, and the password it takes.
pub const SERVER: &str = "https://mail.example.com/EWS/Exchange.asmx";
pub const USER: &str = "ana";
pub const PASSWORD: &str = "certa";

/// An account file that signs in only with [`SERVER`], [`USER`] and [`PASSWORD`], and keeps what it saved.
pub struct FakeAccounts {
    pub saved: Mutex<Option<ServerForm>>,
    /// The mailbox a save opens: another sample, so a test can tell it from the first.
    pub opens: Arc<Sample>,
}

impl Accounts for FakeAccounts {
    fn shown(&self) -> Server {
        self.saved
            .lock()
            .expect("the lock")
            .as_ref()
            .map_or_else(Server::default, |form| Server {
                url: form.url.clone(),
                user: form.user.clone(),
                has_password: !form.password.is_empty(),
            })
    }

    fn check(&self, form: &ServerForm) -> Result<(), Failure> {
        if form.url == SERVER && form.user == USER && form.password == PASSWORD {
            Ok(())
        } else {
            Err("o servidor recusou o usuário ou a senha".to_owned())
        }
    }

    fn save(&self, form: &ServerForm) -> Result<Arc<dyn Mailbox>, Failure> {
        self.check(form)?;
        *self.saved.lock().expect("the lock") = Some(form.clone());
        Ok(self.opens.clone())
    }
}

pub struct Harness {
    handle: WindowHandle<Root>,
    pub view: Entity<MailWindow>,
    pub mailbox: Arc<Sample>,
    pub accounts: Arc<FakeAccounts>,
}

/// The settings the tests start from: Thunderbird's, except that Send goes at once, without the question.
pub fn quick() -> Prefs {
    Prefs {
        confirm_send: false,
        ..Prefs::default()
    }
}

pub fn open(cx: &mut TestAppContext) -> Harness {
    open_with(cx, quick())
}

/// The window over the sample with `prefs` as the settings.
pub fn open_with(cx: &mut TestAppContext, prefs: Prefs) -> Harness {
    let mailbox = Arc::new(Sample::new(today()));
    open_full(cx, mailbox.clone(), mailbox, prefs)
}

/// The window over `source`, which may wrap `mailbox` to change how some calls answer.
pub fn open_over(cx: &mut TestAppContext, source: Arc<dyn Mailbox>, mailbox: Arc<Sample>) -> Harness {
    open_full(cx, source, mailbox, quick())
}

fn open_full(cx: &mut TestAppContext, source: Arc<dyn Mailbox>, mailbox: Arc<Sample>, prefs: Prefs) -> Harness {
    cx.update(|cx| {
        gpui_kit::init(cx);
        pmail_app::bind_keys(cx);
    });
    let accounts = Arc::new(FakeAccounts {
        saved: Mutex::new(None),
        opens: Arc::new(Sample::new(today())),
    });
    let setup = Setup {
        source,
        accounts: accounts.clone(),
        prefs,
        prefs_path: None,
        // Each test runs in a process of its own, so its files do not meet another test's.
        files: std::env::temp_dir().join(format!("pmail-test-{}", std::process::id())),
        today: today(),
    };
    let mut view = None;
    let handle = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let mail = cx.new(|cx| MailWindow::new(setup, window, cx));
        window.focus(&mail.focus_handle(cx), cx);
        view = Some(mail.clone());
        Root::new(mail, window, cx)
    });
    cx.run_until_parked();
    Harness {
        handle,
        view: view.expect("the window built its view"),
        mailbox,
        accounts,
    }
}

impl Harness {
    /// Draws a frame, does `act` in the window, and lets every task it started finish.
    pub fn act<R>(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let out = cx
            .update_window(self.handle.into(), |_, window, cx| {
                window.render_frame(cx);
                act(window, cx)
            })
            .expect("the window is open");
        cx.run_until_parked();
        out
    }

    pub fn click(&self, cx: &mut TestAppContext, id: &str) {
        let id = id.to_owned();
        self.act(cx, |window, cx| window.click(id, cx));
    }

    pub fn right_click(&self, cx: &mut TestAppContext, id: &str) {
        let id = id.to_owned();
        self.act(cx, |window, cx| window.right_click(id, cx));
    }

    pub fn hover(&self, cx: &mut TestAppContext, id: &str) {
        let id = id.to_owned();
        self.act(cx, |window, cx| window.hover(id, cx));
    }

    pub fn press(&self, cx: &mut TestAppContext, key: &str) {
        self.act(cx, |window, cx| window.press(key, cx));
    }

    pub fn type_text(&self, cx: &mut TestAppContext, text: &str) {
        self.act(cx, |window, cx| window.input(text, cx));
    }

    /// The element `id` on the next frame, if it is drawn.
    pub fn find(&self, cx: &mut TestAppContext, id: &str) -> Option<ElementSnapshot> {
        let id = id.to_owned();
        self.act(cx, |window, _| window.try_find(id))
    }

    pub fn shows(&self, cx: &mut TestAppContext, id: &str) -> bool {
        self.find(cx, id).is_some()
    }

    pub fn label(&self, cx: &mut TestAppContext, id: &str) -> Option<String> {
        self.find(cx, id).and_then(|e| e.label().map(str::to_owned))
    }

    pub fn value(&self, cx: &mut TestAppContext, id: &str) -> Option<String> {
        self.find(cx, id).and_then(|e| e.value().map(str::to_owned))
    }

    pub fn selected(&self, cx: &mut TestAppContext) -> Option<String> {
        self.view.read_with(cx, |view, _| view.selected().map(str::to_owned))
    }

    pub fn prefs(&self, cx: &mut TestAppContext) -> Prefs {
        self.view.read_with(cx, |view, _| view.prefs().clone())
    }

    pub fn toast(&self, cx: &mut TestAppContext) -> Option<String> {
        self.view.read_with(cx, |view, _| view.toast().map(str::to_owned))
    }

    /// The place's messages as the mailbox holds them, not as the window shows them.
    pub fn stored(&self, place: &Place) -> Vec<Message> {
        self.mailbox
            .list(place, 200)
            .expect("the sample lists every place")
            .messages
    }

    pub fn stored_ids(&self, place: &Place) -> Vec<String> {
        self.stored(place).into_iter().map(|m| m.id).collect()
    }

    /// The mailbox's events in the week from `today()`'s Sunday, and a week either side.
    pub fn events(&self) -> Vec<Event> {
        let from = (today() - chrono::Duration::days(7))
            .and_hms_opt(0, 0, 0)
            .expect("midnight");
        self.mailbox
            .events(from, from + chrono::Duration::days(21))
            .expect("the sample lists its events")
    }
}
