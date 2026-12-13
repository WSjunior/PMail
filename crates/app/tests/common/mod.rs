//! The window over the sample mailbox, on a fixed day, for the UI tests: each test opens its own and drives it as a
//! person would, by clicks, keys and typing, then checks the mailbox itself.

#![allow(dead_code, reason = "each test binary uses part of the harness")]

use std::sync::Arc;

use chrono::NaiveDate;
use gpui_kit::test::{ElementSnapshot, TestWindowExt as _};
use gpui_kit::{
    App, AppContext as _, Entity, Focusable as _, TestAppContext, Window, WindowHandle, base::Root, px, size,
};
use pmail_app::MailWindow;
use pmail_app::source::{Event, Mailbox, Place, Sample};
use pmail_core::Message;

/// A Sunday: the sample's events fall around it.
pub fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 13).expect("a real day")
}

pub struct Harness {
    handle: WindowHandle<Root>,
    pub view: Entity<MailWindow>,
    pub mailbox: Arc<Sample>,
}

pub fn open(cx: &mut TestAppContext) -> Harness {
    let mailbox = Arc::new(Sample::new(today()));
    open_over(cx, mailbox.clone(), mailbox)
}

/// The window over `source`, which may wrap `mailbox` to change how some calls answer.
pub fn open_over(cx: &mut TestAppContext, source: Arc<dyn Mailbox>, mailbox: Arc<Sample>) -> Harness {
    cx.update(|cx| {
        gpui_kit::init(cx);
        pmail_app::bind_keys(cx);
    });
    let mut view = None;
    let handle = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let mail = cx.new(|cx| MailWindow::new(source, today(), window, cx));
        window.focus(&mail.focus_handle(cx), cx);
        view = Some(mail.clone());
        Root::new(mail, window, cx)
    });
    cx.run_until_parked();
    Harness {
        handle,
        view: view.expect("the window built its view"),
        mailbox,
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
