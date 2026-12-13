//! PMail's window: the sidebar, then the message list and the open message, or the calendar.
//!
//! The look is the Exact version's: Apple Mail's frame (a glass sidebar, action capsules over the message) with
//! Spark's list. What the person does goes to the [`Mailbox`] off the UI thread; the list changes at once and
//! reloads after the server answers.

mod list;
mod reader;
mod sidebar;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _, IntoElement, KeyBinding,
    ParentElement as _, Pixels, Render, RenderImage, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, Window, actions, div, linear_color_stop, linear_gradient, px, rgb,
};
use pmail_core::{Attachment, Message};
use smallvec::smallvec;

use crate::body;
use crate::calendar::CalendarView;
use crate::compose::{Compose, ComposeEvent};
use crate::inbox::Inbox;
use crate::look;
use crate::prefs::Prefs;
use crate::settings::{Pane, SettingsEvent, SettingsView};
use crate::source::{Accounts, Act, Draft, Folder, Mailbox, Place, Respond};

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
        ConfirmSend,
        CancelSend,
        CancelFolder,
    ]
);

/// What the window opens with: where mail comes from, the account file behind the settings, and the settings.
pub struct Setup {
    pub source: Arc<dyn Mailbox>,
    pub accounts: Arc<dyn Accounts>,
    pub prefs: Prefs,
    /// Where changed settings are written; none keeps them for this run only.
    pub prefs_path: Option<std::path::PathBuf>,
    /// Where an attachment is written for the system to open it.
    pub files: std::path::PathBuf,
    pub today: chrono::NaiveDate,
}

const SIDEBAR: f32 = 232.;
/// The sample's account that stands for the person's own: the settings' identity names it.
const SAMPLE_OWN: &str = "Trabalho";
const LIST: f32 = 420.;
/// The reader's side padding: the body is laid out in what is left.
const READER_PAD: f32 = 46.;
/// How many of a folder's newest messages the list asks for.
const LIMIT: u32 = 50;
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
        // Thunderbird's send question: Send is the default button.
        KeyBinding::new("enter", ConfirmSend, Some("Confirm")),
        KeyBinding::new("escape", CancelSend, Some("Confirm")),
        KeyBinding::new("escape", CancelFolder, Some("FolderName")),
    ]);
    crate::compose::bind_keys(cx);
    crate::settings::bind_keys(cx);
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is one thing on screen being open or busy"
)]
pub struct MailWindow {
    source: Arc<dyn Mailbox>,
    accounts_file: Arc<dyn Accounts>,
    prefs: Prefs,
    prefs_path: Option<std::path::PathBuf>,
    files: std::path::PathBuf,
    settings: Option<Entity<SettingsView>>,
    /// The send question is open over the compose sheet.
    asking: bool,
    confirm_focus: FocusHandle,
    /// Marks the open message read once Thunderbird's "after N seconds" has passed.
    read_timer: Option<Task<()>>,
    /// What the toast's "Desfazer" does: the act that puts the message back.
    undo: Option<(Act, Vec<String>)>,
    /// A folder's menu is open, and in it the question whether to delete it.
    folder_menu: Option<String>,
    folder_asking: bool,
    /// A folder's name being typed: for a new folder under a parent (`None` at the top), or a rename.
    folder_edit: Option<FolderEdit>,
    folder_name: Entity<InputState>,
    /// The reader's "Mover para" list is open.
    moving: bool,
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
    /// Counts the toasts, so an answer that arrives late offers "Desfazer" only on the toast it said.
    toast_seq: u64,
    /// The toast (by its `toast_seq`) whose move the server has not answered yet: it stays up until then.
    awaiting: Option<u64>,
    /// A newer folder listing makes an older answer stale.
    folders_generation: u64,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FolderEdit {
    New(Option<String>),
    Rename(String),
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
    links: Vec<body::Link>,
}

impl MailWindow {
    pub fn new(setup: Setup, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Setup {
            source,
            accounts: accounts_file,
            prefs,
            prefs_path,
            files,
            today,
        } = setup;
        let folder_name = cx.new(|cx| InputState::new(window, cx).placeholder("Nome da pasta"));
        let naming = cx.subscribe(&folder_name, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.commit_folder(cx);
            }
        });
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
            accounts_file,
            prefs,
            prefs_path,
            files,
            settings: None,
            asking: false,
            confirm_focus: cx.focus_handle(),
            read_timer: None,
            undo: None,
            folder_menu: None,
            folder_asking: false,
            folder_edit: None,
            folder_name,
            moving: false,
            inbox: Inbox::new(if live { Vec::new() } else { crate::sample::groups() }),
            home: Vec::new(),
            folders: Vec::new(),
            open_folders: Vec::new(),
            selected: None,
            loading: true,
            toast: None,
            toast_timer: None,
            awaiting: None,
            toast_seq: 0,
            folders_generation: 0,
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
            subscriptions: vec![searching, naming],
            poll: None,
        };
        this.reload(cx);
        this.load_folders(cx);
        this.schedule_poll(cx);
        this
    }

    /// Thunderbird's "check for new messages every N minutes", for a real account; a new interval takes at once.
    fn schedule_poll(&mut self, cx: &mut Context<Self>) {
        self.poll = None;
        if !self.source.live() || !self.prefs.check_on {
            return;
        }
        let every = Duration::from_secs(u64::from(self.prefs.minutes.max(1)) * 60);
        self.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(every).await;
                if this.update(cx, Self::reload).is_err() {
                    break;
                }
            }
        }));
    }

    /// The account's name as Thunderbird gives it: the one set, else its address, else the server's user. The name
    /// set in the settings is the first account's, the one its pages edit.
    pub(crate) fn account_label(&self, name: &str) -> String {
        let own = if self.source.live() {
            self.accounts.first().map_or("", String::as_str)
        } else {
            SAMPLE_OWN
        };
        let mine = name == own;
        let set = [self.prefs.name.trim(), self.prefs.email.trim()]
            .into_iter()
            .find(|s| !s.is_empty());
        match set {
            Some(label) if mine => label.to_owned(),
            _ => name.to_owned(),
        }
    }

    /// The settings as they stand.
    #[must_use]
    pub fn prefs(&self) -> &Prefs {
        &self.prefs
    }

    /// Opens the settings on `pane`.
    pub(crate) fn open_settings(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        // The sample's own account is Trabalho; a real one has the account it signed in to.
        let own = if self.source.live() {
            self.accounts.first().map_or("", String::as_str)
        } else {
            SAMPLE_OWN
        };
        let account = self.account_label(own);
        let (prefs, file) = (self.prefs.clone(), self.accounts_file.clone());
        let view = cx.new(|cx| SettingsView::new(pane, prefs, account, file, window, cx));
        let events = cx.subscribe_in(
            &view,
            window,
            |this, _, event: &SettingsEvent, window, cx| match event {
                SettingsEvent::Changed(prefs) => this.apply(prefs.clone(), cx),
                SettingsEvent::Saved(mailbox) => {
                    this.switch(mailbox.clone(), cx);
                    this.say("Conta salva", cx);
                }
                SettingsEvent::Close => {
                    this.settings = None;
                    this.focus.focus(window, cx);
                    cx.notify();
                }
            },
        );
        self.subscriptions.push(events);
        let handle = view.read(cx).focus_handle().clone();
        window.focus(&handle, cx);
        self.settings = Some(view);
        cx.notify();
    }

    /// Takes changed settings: keeps them, and restarts what depends on them.
    fn apply(&mut self, prefs: Prefs, cx: &mut Context<Self>) {
        let polling = (prefs.check_on, prefs.minutes) != (self.prefs.check_on, self.prefs.minutes);
        self.prefs = prefs;
        if let Some(path) = &self.prefs_path
            && let Err(error) = self.prefs.save(path)
        {
            self.say(format!("Não consegui guardar as configurações: {error}"), cx);
        }
        if polling {
            self.schedule_poll(cx);
        }
        cx.notify();
    }

    /// Reads mail from another account: the one the server settings just saved.
    fn switch(&mut self, source: Arc<dyn Mailbox>, cx: &mut Context<Self>) {
        self.accounts = source.accounts();
        self.inbox = Inbox::new(if source.live() {
            Vec::new()
        } else {
            crate::sample::groups()
        });
        self.source = source;
        self.calendar
            .update(cx, |calendar, cx| calendar.set_source(self.source.clone(), cx));
        self.home.clear();
        self.folders.clear();
        self.open_folders.clear();
        self.folder_menu = None;
        self.folder_asking = false;
        self.folder_edit = None;
        self.moving = false;
        self.read_timer = None;
        self.undo = None;
        self.selected = None;
        self.body = None;
        self.pages.clear();
        self.loading = true;
        self.reload(cx);
        self.load_folders(cx);
        self.schedule_poll(cx);
        cx.notify();
    }

    /// Shows `text` in the toast for a while: a few seconds for news, longer for what went wrong.
    fn say(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        let wait = if text.starts_with("Não") { TOAST_PROBLEM } else { TOAST };
        self.toast = Some(text);
        self.toast_seq += 1;
        self.undo = None;
        self.awaiting = None;
        self.hide_toast_in(wait, cx);
        cx.notify();
    }

    /// Takes the toast away after `wait`, unless it is still waiting on the server for its "Desfazer".
    fn hide_toast_in(&mut self, wait: Duration, cx: &mut Context<Self>) {
        self.toast_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                if this.awaiting.is_some() {
                    return;
                }
                this.toast = None;
                this.undo = None;
                cx.notify();
            })
            .ok();
        }));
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

    /// The place the list shows.
    #[must_use]
    pub fn place(&self) -> &Place {
        &self.inbox.place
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
        self.folders_generation += 1;
        let mark = self.folders_generation;
        let source = self.source.clone();
        cx.spawn(async move |this, cx| {
            let folders = cx.background_spawn(async move { source.folders() }).await;
            this.update(cx, |this, cx| {
                if this.folders_generation != mark {
                    return;
                }
                if let Ok(folders) = folders {
                    // A folder that went away (deleted, or under a deleted one) sends the list back to the inbox.
                    let gone = matches!(&this.inbox.place, Place::Folder(id) if !folders.iter().any(|f| &f.id == id));
                    this.folders = folders;
                    if gone {
                        this.go(Place::Inbox, cx);
                    }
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

    /// Opens a message. Thunderbird marks it read as it shows, after some seconds, or never, as the settings say.
    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        if self.selected.as_deref() == Some(id.as_str()) {
            return;
        }
        let unread = self.inbox.messages.iter().any(|m| m.id == id && m.unread);
        self.selected = Some(id.clone());
        self.body = None;
        self.moving = false;
        self.read_timer = None;
        if unread && self.prefs.auto_read {
            if self.prefs.read_delay {
                let wait = Duration::from_secs(u64::from(self.prefs.read_seconds));
                self.read_timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    this.update(cx, |this, cx| {
                        let still = this.selected.as_deref() == Some(id.as_str());
                        if still && this.inbox.messages.iter().any(|m| m.id == id && m.unread) {
                            this.act(Act::Read, vec![id], cx);
                        }
                    })
                    .ok();
                }));
            } else {
                self.act(Act::Read, vec![id], cx);
            }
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
        let mut undo: Option<(Act, u64)> = None;
        let leaves = matches!(
            act,
            Act::Archive | Act::Trash | Act::ToInbox | Act::ToSent | Act::Delete | Act::Move(_)
        );
        // What puts the messages back where they are now, for the toast's "Desfazer"; nothing brings back a deleted one.
        let back = match (&act, &self.inbox.place) {
            (Act::Delete | Act::Read | Act::Unread | Act::Flag | Act::Unflag, _) => None,
            (_, Place::Sent) => Some(Act::ToSent),
            (_, Place::Archive) => Some(Act::Archive),
            (_, Place::Trash) => Some(Act::Trash),
            (_, Place::Folder(id)) => Some(Act::Move(id.clone())),
            _ => Some(Act::ToInbox),
        };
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
                Act::Archive => "Mensagem arquivada".to_owned(),
                Act::Trash => "Mensagem movida para a Lixeira".to_owned(),
                Act::Delete => "Mensagem excluída".to_owned(),
                Act::ToInbox => "Mensagem movida para a Entrada".to_owned(),
                Act::Move(id) => match self.folders.iter().find(|f| &f.id == id) {
                    Some(folder) => format!("Movida para {}", folder.name),
                    None => "Mensagem movida".to_owned(),
                },
                _ => "Mensagem movida".to_owned(),
            };
            self.say(said, cx);
            undo = back.map(|back| (back, self.toast_seq));
            // A slow server must not cost the "Desfazer": the toast stays until it answers.
            self.awaiting = undo.as_ref().map(|(_, seq)| *seq);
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
                let awaited = undo.as_ref().is_some_and(|(_, seq)| this.awaiting == Some(*seq));
                if awaited {
                    this.awaiting = None;
                }
                match done {
                    Err(error) => {
                        this.say(format!("Não consegui: {error}"), cx);
                        this.reload(cx);
                    }
                    Ok(now) => {
                        // "Desfazer" shows once the server has moved them, with the ids they have there now, and only
                        // while the toast still says what was done; it gets the toast's whole time from then.
                        if let Some((back, seq)) = undo
                            && this.toast_seq == seq
                            && this.toast.is_some()
                            && !now.is_empty()
                        {
                            this.undo = Some((back, now));
                            this.hide_toast_in(TOAST, cx);
                        } else if awaited {
                            this.hide_toast_in(TOAST, cx);
                        }
                        if this.generation != mark {
                            this.reload(cx);
                        }
                        if leaves {
                            this.load_folders(cx);
                        }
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

    /// Deletes the open message: to the Trash, or at once when the settings say "Remover imediatamente".
    fn trash(&mut self, cx: &mut Context<Self>) {
        let now = self.prefs.delete_now || self.inbox.place == Place::Trash;
        self.act_on_open(|_, _| if now { Act::Delete } else { Act::Trash }, cx);
    }

    /// The toast's "Desfazer": puts the messages back.
    fn undo(&mut self, cx: &mut Context<Self>) {
        let Some((act, ids)) = self.undo.take() else { return };
        self.toast = None;
        let source = self.source.clone();
        self.generation += 1;
        cx.spawn(async move |this, cx| {
            let done = cx.background_spawn(async move { source.act(&act, &ids) }).await;
            this.update(cx, |this, cx| {
                if let Err(error) = done {
                    this.say(format!("Não consegui desfazer: {error}"), cx);
                }
                this.reload(cx);
                this.load_folders(cx);
            })
        })
        .detach();
        cx.notify();
    }

    /// Moves the open message into one of the account's folders.
    fn move_to(&mut self, folder: String, cx: &mut Context<Self>) {
        self.moving = false;
        self.act_on_open(|_, _| Act::Move(folder), cx);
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
        let mut draft = match (respond, self.open_message()) {
            (Some(respond), Some(m)) => answer(m, respond, live),
            _ => Draft::default(),
        };
        // The signature goes under what the person writes, above a forwarded message, as Thunderbird puts it.
        let signed = match respond {
            None => true,
            Some(Respond::Reply | Respond::ReplyAll) => self.prefs.sign_replies,
            Some(Respond::Forward) => self.prefs.sign_forwards,
        };
        if signed {
            draft.body.insert_str(0, &self.prefs.signature_block());
        }
        let from = from_line(&self.prefs);
        let confirm = self.prefs.confirm_send;
        let sheet = cx.new(|cx| Compose::new(draft, from, confirm, window, cx));
        let events = cx.subscribe_in(
            &sheet,
            window,
            |this, _, event: &ComposeEvent, window, cx| match event {
                ComposeEvent::Send(draft) => {
                    this.asking = false;
                    this.send(draft.clone(), cx);
                }
                ComposeEvent::Ask => {
                    this.asking = true;
                    window.focus(&this.confirm_focus, cx);
                    cx.notify();
                }
                ComposeEvent::Close => {
                    this.asking = false;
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

    /// Thunderbird's send question, answered Enviar: the sheet sends what it holds.
    fn confirm_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asking = false;
        if let Some(sheet) = self.compose.clone() {
            sheet.update(cx, |sheet, cx| sheet.send(window, cx));
        }
        cx.notify();
    }

    /// The send question, answered Cancelar: back to the draft.
    fn cancel_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asking = false;
        if let Some(sheet) = self.compose.clone() {
            sheet.update(cx, |sheet, cx| sheet.focus_first(window, cx));
        }
        cx.notify();
    }

    /// Opens or closes a folder's menu (Nova subpasta, Renomear, Excluir pasta).
    fn toggle_folder_menu(&mut self, id: String, cx: &mut Context<Self>) {
        self.folder_asking = false;
        self.folder_menu = if self.folder_menu.as_deref() == Some(id.as_str()) {
            None
        } else {
            Some(id)
        };
        cx.notify();
    }

    /// Shows the name field for a new folder or a rename, with the name it starts from.
    pub(crate) fn edit_folder(&mut self, edit: FolderEdit, window: &mut Window, cx: &mut Context<Self>) {
        let start = match &edit {
            FolderEdit::New(_) => String::new(),
            FolderEdit::Rename(id) => self
                .folders
                .iter()
                .find(|f| &f.id == id)
                .map_or_else(String::new, |f| f.name.clone()),
        };
        if let FolderEdit::New(Some(parent)) = &edit
            && !self.open_folders.contains(parent)
        {
            self.open_folders.push(parent.clone());
        }
        self.folder_menu = None;
        self.folder_asking = false;
        self.folder_edit = Some(edit);
        self.folder_name.update(cx, |field, cx| {
            field.set_value(start, window, cx);
            field.focus(window, cx);
        });
        cx.notify();
    }

    fn cancel_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.folder_edit = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Enter in the name field: creates or renames the folder on the server, then lists the folders again.
    fn commit_folder(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.folder_edit.clone() else { return };
        let name = self.folder_name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.say("Não dá para criar uma pasta sem nome", cx);
            return;
        }
        // The field closes now and opens again, with what was typed, if the server refuses the name.
        self.folder_edit = None;
        let retry = edit.clone();
        let source = self.source.clone();
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_spawn(async move {
                    match &edit {
                        FolderEdit::New(parent) => source.folder_new(parent.as_deref(), &name).map(|_| "Pasta criada"),
                        FolderEdit::Rename(id) => source.folder_rename(id, &name).map(|()| "Pasta renomeada"),
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                match done {
                    Ok(said) => this.say(said, cx),
                    Err(error) => {
                        this.say(format!("Não consegui salvar a pasta: {error}"), cx);
                        if this.folder_edit.is_none() {
                            this.folder_edit = Some(retry);
                        }
                    }
                }
                this.load_folders(cx);
            })
        })
        .detach();
        cx.notify();
    }

    /// Excluir pasta, confirmed: the folder goes with its subfolders; an open one sends the list back to the inbox.
    fn delete_folder(&mut self, id: String, cx: &mut Context<Self>) {
        self.folder_menu = None;
        self.folder_asking = false;
        let source = self.source.clone();
        let gone = id.clone();
        cx.spawn(async move |this, cx| {
            let done = cx.background_spawn(async move { source.folder_delete(&gone) }).await;
            this.update(cx, |this, cx| {
                match done {
                    Ok(()) => {
                        this.say("Pasta excluída", cx);
                        if this.inbox.place == Place::Folder(id) {
                            this.go(Place::Inbox, cx);
                        }
                    }
                    Err(error) => this.say(format!("Não consegui excluir a pasta: {error}"), cx),
                }
                this.load_folders(cx);
            })
        })
        .detach();
        cx.notify();
    }

    /// Fetches the attachment, writes it to the files folder under its own name and hands it to the system to
    /// open, as Thunderbird opens an attachment.
    pub(crate) fn open_attachment(&mut self, attachment: Attachment, cx: &mut Context<Self>) {
        let (source, folder) = (self.source.clone(), self.files.clone());
        cx.spawn(async move |this, cx| {
            let saved = cx
                .background_spawn(async move {
                    let content = source.attachment(&attachment.id)?;
                    save_attachment(&folder, &attachment, &content).map_err(|e| e.to_string())
                })
                .await;
            this.update(cx, |this, cx| match saved {
                Ok(path) => cx.open_with_system(&path),
                Err(error) => this.say(format!("Não consegui abrir o anexo: {error}"), cx),
            })
        })
        .detach();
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

/// Writes the file under its own name in a folder of its own (two messages' "fatura.pdf" are two files), inside
/// `folder`, which only this user may read: one that someone else made or points elsewhere fails here.
fn save_attachment(folder: &Path, attachment: &Attachment, content: &[u8]) -> std::io::Result<PathBuf> {
    use std::hash::{BuildHasher as _, BuildHasherDefault, DefaultHasher};

    std::fs::create_dir_all(folder)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?;
    }
    let own = folder.join(format!(
        "{:016x}",
        BuildHasherDefault::<DefaultHasher>::default().hash_one(&attachment.id)
    ));
    std::fs::create_dir_all(&own)?;
    let path = own.join(file_name(&attachment.name));
    std::fs::write(&path, content)?;
    Ok(path)
}

/// The last part of an attachment's name, so a name with folders in it stays inside the files folder.
fn file_name(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    if name.is_empty() || name == "." || name == ".." {
        "anexo".to_owned()
    } else {
        name.to_owned()
    }
}

/// Who a message goes out as: "Name <address>", the address alone, or nothing when the identity is empty.
fn from_line(prefs: &Prefs) -> String {
    let (name, email) = (prefs.full_name.trim(), prefs.email.trim());
    match (name.is_empty(), email.is_empty()) {
        (_, true) => String::new(),
        (true, false) => email.to_owned(),
        (false, false) => format!("{name} <{email}>"),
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
            to: if m.reply_to.is_empty() {
                m.from.address.clone()
            } else {
                m.reply_to.clone()
            },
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
            .on_action(cx.listener(|this, _: &CancelFolder, window, cx| this.cancel_folder(window, cx)))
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
            .when(self.asking, |root| root.child(self.confirm_view(cx)))
            .when_some(self.settings.clone(), gpui_kit::ParentElement::child)
            .when_some(self.toast.clone(), |root, toast| root.child(self.toast_view(toast, cx)))
    }
}

impl MailWindow {
    /// Thunderbird's question before a message goes: Enviar is the default, Esc goes back to the draft.
    fn confirm_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("send-confirm-shade")
            .key_context("Confirm")
            .track_focus(&self.confirm_focus)
            .on_action(cx.listener(|this, _: &ConfirmSend, window, cx| this.confirm_send(window, cx)))
            .on_action(cx.listener(|this, _: &CancelSend, window, cx| this.cancel_send(window, cx)))
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui_kit::rgba(0x0f172a33))
            .occlude()
            .child(
                div()
                    .id("send-confirm")
                    .test_support()
                    .aria_label("Enviar mensagem")
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .w(px(440.))
                    .p(px(22.))
                    .rounded(px(18.))
                    .bg(rgb(0xffffff))
                    .shadow(vec![look::shadow(18., 50., -12., 0x0f286480)])
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(gpui_kit::FontWeight::BOLD)
                            .child("Enviar mensagem"),
                    )
                    .child(
                        div()
                            .text_color(rgb(look::SLATE))
                            .child("Tem certeza de que está pronto para enviar esta mensagem?"),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .pt(px(8.))
                            .child(look::plain_button("send-confirm-no", "Cancelar").on_click(
                                cx.listener(|this, _: &gpui_kit::ClickEvent, window, cx| this.cancel_send(window, cx)),
                            ))
                            .child(look::accent_button("send-confirm-yes", "Enviar").on_click(
                                cx.listener(|this, _: &gpui_kit::ClickEvent, window, cx| this.confirm_send(window, cx)),
                            )),
                    ),
            )
    }

    /// The dark pill at the bottom that says what just happened, with "Desfazer" when it can be undone.
    fn toast_view(&self, text: String, cx: &mut Context<Self>) -> impl IntoElement {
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
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .px(px(18.))
                    .py(px(10.))
                    .rounded_full()
                    .bg(rgb(0x1e293b))
                    .text_color(rgb(0xffffff))
                    .text_size(px(13.))
                    .shadow(vec![look::shadow(12., 30., -10., 0x0f2864aa)])
                    .occlude()
                    .child(text)
                    .when(self.undo.is_some(), |toast| {
                        toast.child(
                            div()
                                .id("toast-undo")
                                .test_support()
                                .aria_label("Desfazer")
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(rgb(0x93c5fd))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _: &gpui_kit::ClickEvent, _, cx| this.undo(cx)))
                                .child("Desfazer"),
                        )
                    }),
            )
    }
}

impl PaintedBody {
    #[expect(clippy::cast_precision_loss, reason = "an image's height fits an f32")]
    fn new(key: BodyKey, painted: body::Painted) -> Option<Self> {
        let height = px(painted.height as f32 / key.scale);
        let frame = image::RgbaImage::from_raw(painted.width, painted.height, painted.bgra)?;
        let image = Arc::new(RenderImage::new(smallvec![image::Frame::new(frame)]));
        Some(Self {
            key,
            image,
            height,
            links: painted.links,
        })
    }
}

#[cfg(test)]
mod tests {
    use pmail_core::{Message, Sender};

    use super::answer;
    use crate::source::Respond;

    fn from_list() -> Message {
        Message {
            from: Sender {
                name: "Ana".into(),
                address: "ana@example.com".into(),
            },
            reply_to: "lista@example.com".into(),
            ..Message::default()
        }
    }

    #[test]
    fn a_reply_goes_to_the_address_the_message_asks_for() {
        assert_eq!(answer(&from_list(), Respond::Reply, true).to, "lista@example.com");
    }

    #[test]
    fn a_reply_goes_to_the_sender_when_the_message_names_no_other() {
        let m = Message {
            reply_to: String::new(),
            ..from_list()
        };

        assert_eq!(answer(&m, Respond::Reply, true).to, "ana@example.com");
    }
}
