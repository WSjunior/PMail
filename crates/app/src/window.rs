//! PMail's window: the sidebar, then the message list and the open message, or the calendar.
//!
//! The look is the Exact version's: Apple Mail's frame (a glass sidebar, action capsules over the message) with
//! Spark's list. What the person does goes to the [`Mailbox`] off the UI thread; the list changes at once and
//! reloads after the server answers.

mod list;
mod reader;
mod sidebar;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _, IntoElement, KeyBinding,
    ParentElement as _, Pixels, Render, RenderImage, Styled as _, Subscription, Task, Window, actions, div,
    linear_color_stop, linear_gradient, px, rgb,
};
use pmail_core::Message;
use smallvec::smallvec;

use crate::body;
use crate::calendar::CalendarView;
use crate::compose::{Compose, ComposeEvent};
use crate::inbox::Inbox;
use crate::look;
use crate::source::{Act, Draft, Folder, Mailbox, Place, Respond};

actions!(
    pmail,
    [
        NewMessage,
        Reply,
        ReplyAll,
        Forward,
        ArchiveMessage,
        TrashMessage,
        ToggleFlag,
        ToggleRead,
        NextMessage,
        PreviousMessage,
        NextUnread,
        PreviousUnread,
        FocusSearch,
        Refresh,
    ]
);

const SIDEBAR: f32 = 232.;
const LIST: f32 = 420.;
/// The reader's side padding: the body is laid out in what is left.
const READER_PAD: f32 = 46.;
/// How many of a folder's newest messages the list asks for.
const LIMIT: u32 = 50;
/// How often a real account is asked for new mail.
const POLL: Duration = Duration::from_secs(120);
/// How long a toast stays: news, and what went wrong.
const TOAST: Duration = Duration::from_secs(4);
const TOAST_PROBLEM: Duration = Duration::from_secs(8);

/// Thunderbird's shortcuts. Single letters act only while no field has the focus.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-n", NewMessage, Some("Mail")),
        KeyBinding::new("ctrl-m", NewMessage, Some("Mail")),
        KeyBinding::new("ctrl-r", Reply, Some("Mail")),
        KeyBinding::new("ctrl-shift-r", ReplyAll, Some("Mail")),
        KeyBinding::new("ctrl-l", Forward, Some("Mail")),
        KeyBinding::new("ctrl-k", FocusSearch, Some("Mail")),
        KeyBinding::new("f5", Refresh, Some("Mail")),
        KeyBinding::new("a", ArchiveMessage, Some("Mail && !Input")),
        KeyBinding::new("delete", TrashMessage, Some("Mail && !Input")),
        KeyBinding::new("s", ToggleFlag, Some("Mail && !Input")),
        KeyBinding::new("m", ToggleRead, Some("Mail && !Input")),
        KeyBinding::new("f", NextMessage, Some("Mail && !Input")),
        KeyBinding::new("down", NextMessage, Some("Mail && !Input")),
        KeyBinding::new("b", PreviousMessage, Some("Mail && !Input")),
        KeyBinding::new("up", PreviousMessage, Some("Mail && !Input")),
        KeyBinding::new("n", NextUnread, Some("Mail && !Input")),
        KeyBinding::new("p", PreviousUnread, Some("Mail && !Input")),
    ]);
    crate::compose::bind_keys(cx);
}

pub struct MailWindow {
    source: Arc<dyn Mailbox>,
    accounts: Vec<String>,
    pub(crate) inbox: Inbox,
    /// The inbox's messages as last seen, for the sidebar's counts while another place is open.
    home: Vec<Message>,
    folders: Vec<Folder>,
    /// Folders whose subfolders show.
    open_folders: Vec<String>,
    selected: Option<String>,
    loading: bool,
    /// The last thing the app has to say (sent, archived, an error), shown at the bottom.
    toast: Option<String>,
    /// Clears the toast when its time is up; a newer toast drops it and starts its own.
    toast_timer: Option<Task<()>>,
    search: Entity<InputState>,
    compose: Option<Entity<Compose>>,
    calendar: Entity<CalendarView>,
    focus: FocusHandle,
    /// Bodies fetched, by message id, so a resize repaints without asking the server again.
    pages: HashMap<String, String>,
    body: Option<PaintedBody>,
    painting: Option<BodyKey>,
    /// The body that would not load or paint: not asked for again until the message, width or scale changes.
    failed: Option<BodyKey>,
    /// A draft is on its way: a second Send waits for its answer.
    sending: bool,
    /// A newer list request makes an older answer stale.
    generation: u64,
    subscriptions: Vec<Subscription>,
    /// Lists the open place again every [`POLL`], while the window lives.
    poll: Option<Task<()>>,
}

#[derive(Debug, Clone, PartialEq)]
struct BodyKey {
    id: String,
    /// Logical pixels.
    width: u32,
    scale: f32,
}

struct PaintedBody {
    key: BodyKey,
    image: Arc<RenderImage>,
    height: Pixels,
}

impl MailWindow {
    pub fn new(
        source: Arc<dyn Mailbox>,
        today: chrono::NaiveDate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar"));
        let searching = cx.subscribe(&search, |this: &mut Self, search, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.inbox.query = search.read(cx).value().to_string();
                cx.notify();
            }
        });
        let calendar = cx.new(|cx| CalendarView::new(source.clone(), today, window, cx));
        let live = source.live();
        let mut this = Self {
            accounts: source.accounts(),
            source,
            inbox: Inbox::new(if live { Vec::new() } else { crate::sample::groups() }),
            home: Vec::new(),
            folders: Vec::new(),
            open_folders: Vec::new(),
            selected: None,
            loading: true,
            toast: None,
            toast_timer: None,
            search,
            compose: None,
            calendar,
            focus: cx.focus_handle(),
            pages: HashMap::new(),
            body: None,
            painting: None,
            failed: None,
            sending: false,
            generation: 0,
            subscriptions: vec![searching],
            poll: None,
        };
        this.reload(cx);
        this.load_folders(cx);
        if live {
            this.poll = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(POLL).await;
                    if this.update(cx, Self::reload).is_err() {
                        break;
                    }
                }
            }));
        }
        this
    }

    /// Shows `text` in the toast for a while: a few seconds for news, longer for what went wrong.
    fn say(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        let wait = if text.starts_with("Não") { TOAST_PROBLEM } else { TOAST };
        self.toast = Some(text);
        self.toast_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                this.toast = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// The open message's id.
    #[must_use]
    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    #[must_use]
    pub fn toast(&self) -> Option<&str> {
        self.toast.as_deref()
    }

    /// The messages the list holds now.
    #[must_use]
    pub fn messages(&self) -> &[Message] {
        &self.inbox.messages
    }

    fn open_message(&self) -> Option<&Message> {
        let id = self.selected.as_deref()?;
        self.inbox.messages.iter().find(|m| m.id == id)
    }

    /// Asks the source for the place's messages again.
    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.inbox.place == Place::Calendar {
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        let (source, place) = (self.source.clone(), self.inbox.place.clone());
        cx.spawn(async move |this, cx| {
            let listing = cx.background_spawn(async move { source.list(&place, LIMIT) }).await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                match listing {
                    Ok(listing) => {
                        this.inbox.messages = listing.messages;
                        this.sync_home();
                    }
                    Err(error) => this.say(format!("Não consegui ler a conta: {error}"), cx),
                }
                cx.notify();
            })
        })
        .detach();
    }

    /// Keeps the sidebar's counts in step with the inbox while it is open.
    fn sync_home(&mut self) {
        if self.inbox.place == Place::Inbox {
            self.home.clone_from(&self.inbox.messages);
        }
    }

    fn load_folders(&mut self, cx: &mut Context<Self>) {
        let source = self.source.clone();
        cx.spawn(async move |this, cx| {
            let folders = cx.background_spawn(async move { source.folders() }).await;
            this.update(cx, |this, cx| {
                if let Ok(folders) = folders {
                    this.folders = folders;
                    cx.notify();
                }
            })
        })
        .detach();
    }

    fn go(&mut self, place: Place, cx: &mut Context<Self>) {
        if self.inbox.place == place {
            return;
        }
        self.inbox.place = place;
        self.inbox.messages.clear();
        self.selected = None;
        self.body = None;
        self.loading = true;
        if self.inbox.place == Place::Calendar {
            self.calendar.update(cx, CalendarView::reload);
        }
        self.reload(cx);
        cx.notify();
    }

    fn pick_category(&mut self, category: pmail_core::Category, cx: &mut Context<Self>) {
        self.inbox.category = category;
        cx.notify();
    }

    /// Opens a message, which marks it read (Thunderbird's default: at once).
    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        if self.selected.as_deref() == Some(id.as_str()) {
            return;
        }
        let unread = self.inbox.messages.iter().any(|m| m.id == id && m.unread);
        self.selected = Some(id.clone());
        self.body = None;
        if unread {
            self.act(Act::Read, vec![id], cx);
        }
        cx.notify();
    }

    /// Opens the next or the previous message in the list's order, `unread` ones only if asked.
    fn step(&mut self, forward: bool, unread: bool, cx: &mut Context<Self>) {
        let view = self.inbox.view();
        let order = view.order(&self.inbox.expanded);
        let at = self
            .selected
            .as_ref()
            .and_then(|id| order.iter().position(|m| &m.id == id));
        let candidates: Vec<&Message> = match (at, forward) {
            (Some(i), true) => order.iter().skip(i + 1).copied().collect(),
            (Some(i), false) => order.iter().take(i).rev().copied().collect(),
            (None, true) => order.clone(),
            (None, false) => order.iter().rev().copied().collect(),
        };
        let next = candidates
            .into_iter()
            .find(|m| !unread || m.unread)
            .map(|m| m.id.clone());
        if let Some(id) = next {
            self.select(id, cx);
        }
    }

    /// Does `act` on `ids`: the list changes at once, the source after.
    fn act(&mut self, act: Act, ids: Vec<String>, cx: &mut Context<Self>) {
        let leaves = matches!(act, Act::Archive | Act::Trash | Act::ToInbox | Act::Move(_));
        match act {
            Act::Read => self.inbox.set(&ids, |m| m.unread = false),
            Act::Unread => self.inbox.set(&ids, |m| m.unread = true),
            Act::Flag => self.inbox.set(&ids, |m| m.flagged = true),
            Act::Unflag => self.inbox.set(&ids, |m| m.flagged = false),
            _ => {}
        }
        if leaves {
            // The next message opens in its place, as in Thunderbird.
            let next = self.selected.as_ref().filter(|id| ids.contains(id)).and_then(|_| {
                let view = self.inbox.view();
                let order = view.order(&self.inbox.expanded);
                let at = order.iter().position(|m| ids.contains(&m.id))?;
                order
                    .iter()
                    .skip(at + 1)
                    .chain(order.iter().take(at).rev())
                    .find(|m| !ids.contains(&m.id))
                    .map(|m| m.id.clone())
            });
            let leaving_open = self.selected.as_ref().is_some_and(|id| ids.contains(id));
            self.inbox.remove(&ids);
            if leaving_open {
                self.selected = None;
                self.body = None;
            }
            let said = match &act {
                Act::Archive => "Mensagem arquivada",
                Act::Trash => "Mensagem movida para a Lixeira",
                Act::ToInbox => "Mensagem movida para a Entrada",
                _ => "Mensagem movida",
            };
            self.say(said, cx);
            if let Some(next) = next {
                self.select(next, cx);
            }
        }
        self.sync_home();
        // A listing asked for before the change would bring it back: it is dropped, and one asked for while the
        // server applies the change is asked for again once it has.
        self.generation += 1;
        let mark = self.generation;
        let source = self.source.clone();
        cx.spawn(async move |this, cx| {
            let done = cx.background_spawn(async move { source.act(&act, &ids) }).await;
            this.update(cx, |this, cx| {
                if let Err(error) = done {
                    this.say(format!("Não consegui: {error}"), cx);
                    this.reload(cx);
                } else {
                    if this.generation != mark {
                        this.reload(cx);
                    }
                    if leaves {
                        this.load_folders(cx);
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn act_on_open(&mut self, act: impl FnOnce(&Message, &Place) -> Act, cx: &mut Context<Self>) {
        if let Some(m) = self.open_message() {
            let act = act(m, &self.inbox.place);
            let id = m.id.clone();
            self.act(act, vec![id], cx);
        }
    }

    fn archive(&mut self, cx: &mut Context<Self>) {
        self.act_on_open(
            |_, place| {
                if matches!(place, Place::Archive | Place::Trash) {
                    Act::ToInbox
                } else {
                    Act::Archive
                }
            },
            cx,
        );
    }

    fn trash(&mut self, cx: &mut Context<Self>) {
        self.act_on_open(|_, _| Act::Trash, cx);
    }

    fn toggle_flag(&mut self, cx: &mut Context<Self>) {
        self.act_on_open(|m, _| if m.flagged { Act::Unflag } else { Act::Flag }, cx);
    }

    fn toggle_read(&mut self, cx: &mut Context<Self>) {
        self.act_on_open(|m, _| if m.unread { Act::Read } else { Act::Unread }, cx);
    }

    /// Opens the compose sheet, blank or answering the open message.
    fn compose(&mut self, respond: Option<Respond>, window: &mut Window, cx: &mut Context<Self>) {
        let live = self.source.live();
        let draft = match (respond, self.open_message()) {
            (Some(respond), Some(m)) => answer(m, respond, live),
            _ => Draft::default(),
        };
        let sheet = cx.new(|cx| Compose::new(draft, window, cx));
        let events = cx.subscribe_in(
            &sheet,
            window,
            |this, _, event: &ComposeEvent, window, cx| match event {
                ComposeEvent::Send(draft) => this.send(draft.clone(), cx),
                ComposeEvent::Close => {
                    this.compose = None;
                    this.focus.focus(window, cx);
                    cx.notify();
                }
            },
        );
        self.subscriptions.push(events);
        sheet.update(cx, |sheet, cx| sheet.focus_first(window, cx));
        self.compose = Some(sheet);
        cx.notify();
    }

    fn send(&mut self, draft: Draft, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        self.sending = true;
        self.say("Enviando…", cx);
        let source = self.source.clone();
        cx.spawn(async move |this, cx| {
            let sent = cx.background_spawn(async move { source.send(&draft) }).await;
            this.update(cx, |this, cx| {
                this.sending = false;
                match sent {
                    Ok(()) => {
                        this.compose = None;
                        this.say("Mensagem enviada", cx);
                        if this.inbox.place == Place::Sent {
                            this.reload(cx);
                        }
                    }
                    // The sheet stays open, so a refused message keeps everything typed.
                    Err(error) => this.say(format!("Não foi enviada: {error}"), cx),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// Starts painting the open message's body when what is on screen is for another message, width or scale.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the pane is a few thousand pixels"
    )]
    fn paint_body(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(message) = self.open_message() else { return };
        let width = (f32::from(window.viewport_size().width) - SIDEBAR - 20. - LIST - 2. * READER_PAD).max(240.);
        let key = BodyKey {
            id: message.id.clone(),
            width: width as u32,
            scale: window.scale_factor(),
        };
        if self.body.as_ref().is_some_and(|b| b.key == key)
            || self.painting.as_ref() == Some(&key)
            || self.failed.as_ref() == Some(&key)
        {
            return;
        }
        self.painting = Some(key.clone());
        let (source, page) = (self.source.clone(), self.pages.get(&key.id).cloned());
        cx.spawn(async move |this, cx| {
            let job = key.clone();
            #[expect(clippy::cast_precision_loss, reason = "a pane's width fits an f32")]
            let painted = cx
                .background_spawn(async move {
                    let html = match page {
                        Some(html) => html,
                        None => source.body(&job.id)?,
                    };
                    let painted = body::paint(&html, job.width as f32, job.scale);
                    Ok::<_, String>((html, painted))
                })
                .await;
            this.update(cx, |this, cx| {
                if this.painting.as_ref() != Some(&key) {
                    return;
                }
                this.painting = None;
                match painted {
                    Ok((html, painted)) => {
                        this.pages.insert(key.id.clone(), html);
                        this.body = PaintedBody::new(key.clone(), painted);
                        if this.body.is_none() {
                            this.failed = Some(key);
                        }
                    }
                    Err(error) => {
                        this.failed = Some(key);
                        this.say(format!("Não consegui abrir a mensagem: {error}"), cx);
                    }
                }
                cx.notify();
            })
        })
        .detach();
    }
}

/// The draft that answers or forwards `m`. A real account's server puts the original below what is typed; the
/// sample writes it in.
fn answer(m: &Message, respond: Respond, live: bool) -> Draft {
    let strip = |subject: &str, prefixes: &[&str]| {
        let mut s = subject.trim();
        while let Some(rest) = prefixes.iter().find_map(|p| s.strip_prefix(p)) {
            s = rest.trim_start();
        }
        s.to_owned()
    };
    match respond {
        Respond::Reply | Respond::ReplyAll => Draft {
            to: m.from.address.clone(),
            subject: format!("Re: {}", strip(&m.subject, &["Re:", "RE:", "re:"])),
            answers: Some((m.id.clone(), respond)),
            ..Draft::default()
        },
        Respond::Forward => Draft {
            subject: format!("Enc: {}", strip(&m.subject, &["Enc:", "ENC:", "Fwd:", "FW:", "Fw:"])),
            body: if live {
                String::new()
            } else {
                format!(
                    "\n\n---------- Mensagem encaminhada ----------\nDe: {} <{}>\nAssunto: {}\n\n{}",
                    m.from.name, m.from.address, m.subject, m.body
                )
            },
            answers: Some((m.id.clone(), respond)),
            ..Draft::default()
        },
    }
}

impl Focusable for MailWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MailWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let calendar = self.inbox.place == Place::Calendar;
        if !calendar {
            self.paint_body(window, cx);
        }
        div()
            .id("app")
            .key_context("Mail")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &NewMessage, window, cx| this.compose(None, window, cx)))
            .on_action(cx.listener(|this, _: &Reply, window, cx| this.compose(Some(Respond::Reply), window, cx)))
            .on_action(cx.listener(|this, _: &ReplyAll, window, cx| this.compose(Some(Respond::ReplyAll), window, cx)))
            .on_action(cx.listener(|this, _: &Forward, window, cx| this.compose(Some(Respond::Forward), window, cx)))
            .on_action(cx.listener(|this, _: &ArchiveMessage, _, cx| this.archive(cx)))
            .on_action(cx.listener(|this, _: &TrashMessage, _, cx| this.trash(cx)))
            .on_action(cx.listener(|this, _: &ToggleFlag, _, cx| this.toggle_flag(cx)))
            .on_action(cx.listener(|this, _: &ToggleRead, _, cx| this.toggle_read(cx)))
            .on_action(cx.listener(|this, _: &NextMessage, _, cx| this.step(true, false, cx)))
            .on_action(cx.listener(|this, _: &PreviousMessage, _, cx| this.step(false, false, cx)))
            .on_action(cx.listener(|this, _: &NextUnread, _, cx| this.step(true, true, cx)))
            .on_action(cx.listener(|this, _: &PreviousUnread, _, cx| this.step(false, true, cx)))
            .on_action(cx.listener(|this, _: &Refresh, _, cx| {
                this.failed = None;
                this.reload(cx);
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                this.search.update(cx, |search, cx| search.focus(window, cx));
            }))
            .relative()
            .flex()
            .size_full()
            .font_family(look::TEXT)
            .text_color(rgb(look::INK))
            .text_size(px(13.))
            .line_height(gpui_kit::relative(1.3))
            .bg(linear_gradient(
                160.,
                linear_color_stop(rgb(0xd5e3fd), 0.),
                linear_color_stop(rgb(0xeaf1fb), 0.55),
            ))
            .child(self.sidebar(cx))
            .when(calendar, |root| root.child(self.calendar.clone()))
            .when(!calendar, |root| root.child(self.list(cx)).child(self.reader(cx)))
            .when_some(self.compose.clone(), |root, sheet| {
                root.child(div().absolute().right(px(24.)).bottom(px(24.)).child(sheet))
            })
            .when_some(self.toast.clone(), |root, toast| root.child(toast_view(toast)))
    }
}

impl PaintedBody {
    #[expect(clippy::cast_precision_loss, reason = "an image's height fits an f32")]
    fn new(key: BodyKey, painted: body::Painted) -> Option<Self> {
        let height = px(painted.height as f32 / key.scale);
        let frame = image::RgbaImage::from_raw(painted.width, painted.height, painted.bgra)?;
        let image = Arc::new(RenderImage::new(smallvec![image::Frame::new(frame)]));
        Some(Self { key, image, height })
    }
}

/// The dark pill at the bottom that says what just happened.
fn toast_view(text: String) -> impl IntoElement {
    div()
        .absolute()
        .bottom(px(22.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .id("toast")
                .px(px(18.))
                .py(px(10.))
                .rounded_full()
                .bg(rgb(0x1e293b))
                .text_color(rgb(0xffffff))
                .text_size(px(13.))
                .shadow(vec![look::shadow(12., 30., -10., 0x0f2864aa)])
                .child(text),
        )
}
