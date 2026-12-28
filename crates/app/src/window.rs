//! PMail's window: the sidebar, then the message list and the open message, or the calendar.
//!
//! The look is the Exact version's: Apple Mail's frame (a glass sidebar, action capsules over the message) with
//! Spark's list. What the person does goes to the [`Mailbox`] off the UI thread; the list changes at once and
//! reloads after the server answers.

mod assistant;
mod list;
mod page;
mod reader;
mod sidebar;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _, IntoElement, KeyBinding,
    ParentElement as _, Render, RenderImage, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, Window, actions, div, linear_color_stop, linear_gradient, px, rgb,
};
use pmail_core::{Attachment, Message};

use crate::administration::AdminView;
use crate::body;
use crate::calendar::CalendarView;
use crate::compose::{Compose, ComposeEvent};
use crate::contacts::{ContactsEvent, ContactsView};
use crate::inbox::Inbox;
use crate::look;
use crate::organization::Organizations;
use crate::prefs::Prefs;
use crate::settings::{Pane, SettingsEvent, SettingsView};
use crate::source::{Accounts, Act, AddressBooks, Draft, Folder, Identity, Mailbox, Place, Respond};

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
        CopyText,
        SelectAllText,
        ToggleAssistant,
    ]
);

/// What the window opens with: where mail comes from, and the profile's accounts, settings and address books.
pub struct Setup {
    pub source: Arc<dyn Mailbox>,
    pub accounts: Arc<dyn Accounts>,
    pub books: Arc<dyn AddressBooks>,
    /// The organizations the Administração screen reaches.
    pub organizations: Arc<dyn Organizations>,
    /// Runs the assistant's agent.
    pub runner: Arc<dyn crate::assistant::Runner>,
    /// Where an attachment is written for the system to open it.
    pub files: std::path::PathBuf,
    pub today: chrono::NaiveDate,
}

const RAIL: f32 = 64.;
const SIDEBAR: f32 = 232.;
const LIST: f32 = 420.;
/// The reader's side padding: the body is laid out in what is left.
const READER_PAD: f32 = 46.;
/// How many of a folder's newest messages the list asks for.
const LIMIT: u32 = 50;
/// How often the window looks whether the background sync changed what it shows.
const WATCH: Duration = Duration::from_secs(2);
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
        KeyBinding::new("ctrl-j", ToggleAssistant, Some("Mail")),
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
        KeyBinding::new("ctrl-c", CopyText, Some("Mail && !Input")),
        KeyBinding::new("cmd-c", CopyText, Some("Mail && !Input")),
        KeyBinding::new("ctrl-a", SelectAllText, Some("Mail && !Input")),
        KeyBinding::new("cmd-a", SelectAllText, Some("Mail && !Input")),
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
    books: Arc<dyn AddressBooks>,
    prefs: Prefs,
    files: std::path::PathBuf,
    settings: Option<Entity<SettingsView>>,
    /// The address books, made when Contatos first opens.
    contacts: Option<Entity<ContactsView>>,
    organizations: Arc<dyn Organizations>,
    /// The accounts whose organization is administered: the rail's Administração shows when there is one.
    administered: Vec<(i64, String)>,
    /// The Administração screen, made when it first opens.
    admin: Option<Entity<AdminView>>,
    /// The first account's identity, for the rail's avatar.
    me: Option<Identity>,
    /// Accounts whose last sync failed, by name, with why.
    problems: Vec<(String, String)>,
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
    /// Folders and accounts whose subfolders show.
    open_folders: Vec<String>,
    /// Accounts already shown once: a new one starts open, as in Thunderbird, and stays as the user leaves it.
    seen_accounts: Vec<String>,
    selected: Option<String>,
    /// The message [`MailWindow::reveal`] opens once the inbox is listed.
    revealing: Option<String>,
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
    /// A newer reading of the accounts makes an older answer stale.
    accounts_generation: u64,
    search: Entity<InputState>,
    compose: Option<Entity<Compose>>,
    calendar: Entity<CalendarView>,
    /// The ✦ panel beside the reader.
    assistant: assistant::Assistant,
    focus: FocusHandle,
    /// The open message's body, by its id, so a resize repaints without reading it again; another message's
    /// replaces it, since bodies are kept in the store.
    page: Option<(String, String)>,
    body: Option<ShownBody>,
    /// Pictures of bodies no longer shown, to take off the GPU on the next frame.
    spent: Vec<Arc<RenderImage>>,
    /// The pictures, stylesheets and fonts bodies load, shared by every body of the window.
    web: body::Web,
    /// What of the open body is selected, as offsets in its page's text.
    selection: Option<page::Selection>,
    painting: Option<BodyKey>,
    /// The body that would not load or lay out: not asked for again until the message or width changes.
    failed: Option<BodyKey>,
    /// A draft is on its way: a second Send waits for its answer.
    sending: bool,
    /// A newer list request makes an older answer stale.
    generation: u64,
    subscriptions: Vec<Subscription>,
    /// Reads the open place and the folders again when the store changed, while the window lives.
    watch: Option<Task<()>>,
    /// The store's change count the window last read.
    seen: u64,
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
    /// Device pixels per logical one, in hundredths: the drawn parts of a body are as sharp as the screen.
    scale: u32,
}

struct ShownBody {
    key: BodyKey,
    page: Arc<body::Page>,
    images: Arc<Vec<Arc<RenderImage>>>,
    /// What it loads arrived after it was laid out: it is laid out again, and shows meanwhile.
    stale: bool,
}

impl MailWindow {
    pub fn new(setup: Setup, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Setup {
            source,
            accounts: accounts_file,
            books,
            organizations,
            runner,
            files,
            today,
        } = setup;
        let prefs = accounts_file.prefs();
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
        let (assistant, assisting) = assistant::Assistant::new(runner, window, cx);
        let live = source.live();
        let mut this = Self {
            accounts: Vec::new(),
            source,
            accounts_file,
            books,
            prefs,
            files,
            settings: None,
            contacts: None,
            organizations,
            administered: Vec::new(),
            admin: None,
            me: None,
            problems: Vec::new(),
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
            seen_accounts: Vec::new(),
            selected: None,
            revealing: None,
            loading: true,
            toast: None,
            toast_timer: None,
            awaiting: None,
            toast_seq: 0,
            folders_generation: 0,
            accounts_generation: 0,
            search,
            compose: None,
            calendar,
            assistant,
            focus: cx.focus_handle(),
            page: None,
            body: None,
            spent: Vec::new(),
            web: body::Web::online(),
            selection: None,
            painting: None,
            failed: None,
            sending: false,
            generation: 0,
            subscriptions: vec![searching, naming, assisting],
            watch: None,
            seen: 0,
        };
        this.seen = this.source.version();
        this.load_accounts(true, window, cx);
        this.reload(cx);
        this.load_folders(cx);
        this.watch(cx);
        // The app tells of updates through a global: redraw when it changes.
        cx.observe_global::<crate::update::Banner>(|_, cx| cx.notify()).detach();
        this
    }

    /// Reads the accounts and the identities off the UI thread, then shows them: the sidebar's accounts and the
    /// identity by the avatar. On the `first` reading, a profile with no account opens Account Setup, as
    /// Thunderbird's first run does.
    fn load_accounts(&mut self, first: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.accounts_generation += 1;
        let mark = self.accounts_generation;
        let source = self.source.clone();
        let organizations = self.organizations.clone();
        cx.spawn_in(window, async move |this, cx| {
            let (accounts, identities, administered) = cx
                .background_spawn(async move { (source.accounts(), source.identities(), organizations.administered()) })
                .await;
            this.update_in(cx, |this, window, cx| {
                if this.accounts_generation != mark {
                    return;
                }
                this.accounts = accounts;
                if administered != this.administered {
                    this.admin = None;
                    if this.inbox.place == Place::Admin && administered.is_empty() {
                        this.go(Place::Inbox, cx);
                    }
                }
                this.administered = administered;
                this.me = identities.into_iter().next();
                if let Place::Account(name) = &this.inbox.place
                    && !this.accounts.contains(name)
                {
                    this.go(Place::Inbox, cx);
                }
                if first && this.source.live() && this.accounts.is_empty() {
                    this.open_settings(Pane::AddAccount, window, cx);
                }
                cx.notify();
            })
        })
        .detach();
    }

    /// Follows the background sync: when the store changed since the window last read it, the open place, the
    /// folders and the accounts are read again. The checking itself is the engine's, at each account's interval.
    /// The store is read off the UI thread; only the answers are applied on it.
    fn watch(&mut self, cx: &mut Context<Self>) {
        if !self.source.live() {
            return;
        }
        self.watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(WATCH).await;
                let Ok((source, seen)) = this.read_with(cx, |this, _| (this.source.clone(), this.seen)) else {
                    break;
                };
                let (now, accounts, problems) = cx
                    .background_spawn(async move {
                        let now = source.version();
                        let accounts = (now != seen).then(|| source.accounts());
                        (now, accounts, source.problems())
                    })
                    .await;
                let changed = this.update(cx, |this, cx| {
                    if let Some(accounts) = accounts
                        && now != this.seen
                    {
                        this.seen = now;
                        this.accounts = accounts;
                        this.reload(cx);
                        this.load_folders(cx);
                    }
                    if problems != this.problems {
                        this.problems = problems;
                        cx.notify();
                    }
                });
                if changed.is_err() {
                    break;
                }
            }
        }));
    }

    /// Whether a message is being written: what a restart of the window would lose.
    #[must_use]
    pub fn writing(&self) -> bool {
        self.compose.is_some()
    }

    /// The settings as they stand.
    #[must_use]
    pub fn prefs(&self) -> &Prefs {
        &self.prefs
    }

    /// Opens the settings on `pane`.
    pub(crate) fn open_settings(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        let accounts = self.accounts_file.clone();
        let organizations = self.organizations.clone();
        let view = cx.new(|cx| SettingsView::new(pane, accounts, organizations, window, cx));
        let events = cx.subscribe_in(
            &view,
            window,
            |this, _, event: &SettingsEvent, window, cx| match event {
                SettingsEvent::Changed(prefs) => this.apply(prefs.clone(), cx),
                SettingsEvent::Accounts => this.accounts_changed(window, cx),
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

    /// Takes changed settings and keeps them in the profile.
    fn apply(&mut self, prefs: Prefs, cx: &mut Context<Self>) {
        self.prefs = prefs;
        if let Err(error) = self.accounts_file.save_prefs(&self.prefs) {
            self.say(format!("Não consegui guardar as configurações: {error}"), cx);
        }
        cx.notify();
    }

    /// An account was added, changed or removed: the sidebar and the list read the accounts again.
    fn accounts_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_accounts(false, window, cx);
        self.reload(cx);
        self.load_folders(cx);
        self.calendar.update(cx, CalendarView::reload);
        cx.notify();
    }

    /// Shows the address books, made on first use.
    pub(crate) fn open_contacts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.contacts.is_none() {
            let books = self.books.clone();
            let view = cx.new(|cx| ContactsView::new(books, window, cx));
            let events = cx.subscribe_in(
                &view,
                window,
                |this, _, event: &ContactsEvent, window, cx| match event {
                    ContactsEvent::Write(line) => {
                        let draft = Draft {
                            to: line.clone(),
                            ..Draft::default()
                        };
                        this.compose_draft(draft, None, window, cx);
                    }
                },
            );
            self.subscriptions.push(events);
            self.contacts = Some(view);
        }
        self.go(Place::Contacts, cx);
    }

    /// Shows the Administração screen, made on first use (and again when the organizations administered change).
    pub(crate) fn open_admin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.administered.is_empty() {
            return;
        }
        if self.admin.is_none() {
            let (organizations, administered) = (self.organizations.clone(), self.administered.clone());
            self.admin = Some(cx.new(|cx| AdminView::new(organizations, administered, window, cx)));
        }
        self.go(Place::Admin, cx);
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

    /// Opens the inbox on message `id`, as a click on its notification asks.
    pub fn reveal(&mut self, id: i64, cx: &mut Context<Self>) {
        let id = id.to_string();
        if self.inbox.place == Place::Inbox && self.inbox.messages.iter().any(|m| m.id == id) {
            self.select(id, cx);
            return;
        }
        // Opened once the inbox's listing, which a new message may not be in yet, comes back.
        self.revealing = Some(id);
        if self.inbox.place == Place::Inbox {
            self.reload(cx);
        } else {
            self.go(Place::Inbox, cx);
        }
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

    /// The open place's name, as the list's title says it.
    fn place_title(&self) -> String {
        let folder_name = self
            .folders
            .iter()
            .find(|f| Place::Folder(f.id.clone()) == self.inbox.place)
            .map(|f| f.name.as_str());
        self.inbox.title(folder_name)
    }

    /// Asks the source for the place's messages again.
    fn reload(&mut self, cx: &mut Context<Self>) {
        if matches!(self.inbox.place, Place::Calendar | Place::Contacts | Place::Admin) {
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
                        if let Some(id) = this.revealing.take()
                            && this.inbox.messages.iter().any(|m| m.id == id)
                        {
                            this.select(id, cx);
                        }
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
                    for account in folders.iter().filter(|f| f.account) {
                        if !this.seen_accounts.contains(&account.id) {
                            this.seen_accounts.push(account.id.clone());
                            this.open_folders.push(account.id.clone());
                        }
                    }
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
        self.moving = false;
        self.inbox.place = place;
        self.inbox.messages.clear();
        self.selected = None;
        self.set_body(None);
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
        self.set_body(None);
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
                self.set_body(None);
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
                            // An empty id is a message deleted for good: an account set to delete at once.
                            && now.iter().all(|id| !id.is_empty())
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

    /// Deletes the open message: to the Trash, or at once in the Trash. An account set to "Remover imediatamente"
    /// deletes at once from anywhere: the mailbox turns its Trash into a Delete.
    fn trash(&mut self, cx: &mut Context<Self>) {
        let now = self.inbox.place == Place::Trash;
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
        self.compose_typed(respond, None, window, cx);
    }

    /// Opens the compose sheet answering the open message with a quick reply's words already typed.
    pub(crate) fn quick_reply(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.compose_typed(Some(Respond::Reply), Some(text), window, cx);
    }

    fn compose_typed(
        &mut self,
        respond: Option<Respond>,
        typed: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let live = self.source.live();
        let answered = respond.and_then(|r| self.open_message().map(|m| (r, m)));
        let draft = answered.map_or_else(Draft::default, |(respond, m)| Draft::answering(m, respond, live));
        let account = answered.map(|(_, m)| m.account.clone());
        self.open_compose(draft, account, typed, window, cx);
    }

    /// Opens the compose sheet on `draft`, as a `pmail rascunho` an agent ran asks.
    pub fn open_draft(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        self.compose_draft(draft, None, window, cx);
    }

    /// Opens the compose sheet on `draft`; a reply goes from the account the message came to (`account`), anything
    /// else from the first.
    fn compose_draft(&mut self, draft: Draft, account: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_compose(draft, account, None, window, cx);
    }

    /// Opens the compose sheet on `draft`, with `typed` as its text when given, once the identities are read off the
    /// UI thread.
    fn open_compose(
        &mut self,
        draft: Draft,
        account: Option<String>,
        typed: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = self.source.clone();
        cx.spawn_in(window, async move |this, cx| {
            let identities = cx.background_spawn(async move { source.identities() }).await;
            this.update_in(cx, |this, window, cx| {
                this.show_compose(draft, account, identities, window, cx);
                if let (Some(text), Some(sheet)) = (typed, this.compose.clone()) {
                    sheet.update(cx, |sheet, cx| sheet.set_body(&text, window, cx));
                }
            })
        })
        .detach();
    }

    fn show_compose(
        &mut self,
        draft: Draft,
        account: Option<String>,
        identities: Vec<Identity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let respond = draft.answers.as_ref().map(|(_, how)| *how);
        let chosen = account
            .and_then(|account| identities.iter().position(|i| i.account == account))
            .or_else(|| identities.iter().position(|i| i.id == draft.from))
            .unwrap_or(0);
        let confirm = self.prefs.confirm_send;
        let source = self.source.clone();
        let sheet = cx.new(|cx| Compose::new(draft, respond, identities, chosen, source, confirm, window, cx));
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

    /// Starts laying out the open message's body when what is on screen is for another message or width.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the pane is a few thousand pixels"
    )]
    fn paint_body(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for image in self.spent.drain(..) {
            // Only fails for an image the GPU never got, which then holds nothing to free.
            let _ = window.drop_image(image);
        }
        let Some(message) = self.open_message() else { return };
        let panel = if self.assistant.open { assistant::WIDTH } else { 0. };
        let width =
            (f32::from(window.viewport_size().width) - RAIL - SIDEBAR - 10. - LIST - panel - 2. * READER_PAD).max(240.);
        let scale = window.scale_factor();
        let key = BodyKey {
            id: message.id.clone(),
            width: width as u32,
            scale: (scale * 100.).round() as u32,
        };
        if self.body.as_ref().is_some_and(|b| b.key == key && !b.stale)
            || self.painting.as_ref() == Some(&key)
            || self.failed.as_ref() == Some(&key)
        {
            return;
        }
        self.painting = Some(key.clone());
        let page = self
            .page
            .as_ref()
            .filter(|(id, _)| *id == key.id)
            .map(|(_, html)| html.clone());
        let source = self.source.clone();
        let web = self.web.clone();
        cx.spawn(async move |this, cx| {
            let job = key.clone();
            #[expect(clippy::cast_precision_loss, reason = "a pane's width fits an f32")]
            let painted = cx
                .background_spawn(async move {
                    let html = match page {
                        Some(html) => html,
                        None => source.body(&job.id)?,
                    };
                    let mut page = body::render(&html, job.width as f32, scale, &web);
                    let images = page::images(&mut page);
                    Ok::<_, String>((html, page, images))
                })
                .await;
            this.update(cx, |this, cx| {
                if this.painting.as_ref() != Some(&key) {
                    return;
                }
                this.painting = None;
                match painted {
                    Ok((html, page, images)) => {
                        this.page = Some((key.id.clone(), html));
                        // A selection outlives a new width only while it still covers the same words.
                        let kept = this
                            .selection
                            .zip(this.body.as_ref())
                            .is_some_and(|(selection, shown)| {
                                shown.key.id == key.id
                                    && shown.page.text.get(selection.range()) == page.text.get(selection.range())
                            });
                        if !kept {
                            this.selection = None;
                        }
                        if !page.waiting.is_empty() {
                            this.reload_when_fetched(key.clone(), page.waiting.clone(), cx);
                        }
                        this.set_body(Some(ShownBody {
                            key,
                            page: Arc::new(page),
                            images: Arc::new(images),
                            stale: false,
                        }));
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

    /// Shows `body` in place of the one shown, whose pictures leave the GPU on the next frame.
    fn set_body(&mut self, body: Option<ShownBody>) {
        if let Some(old) = std::mem::replace(&mut self.body, body) {
            self.spent.extend(old.images.iter().cloned());
        }
    }

    /// Lays the body out again once what it asked the web for has arrived, if it is still the one shown.
    fn reload_when_fetched(&self, key: BodyKey, waiting: Vec<String>, cx: &mut Context<Self>) {
        let web = self.web.clone();
        cx.spawn(async move |this, cx| {
            cx.background_spawn(async move { web.settle(&waiting) }).await;
            this.update(cx, |this, cx| {
                if let Some(body) = this.body.as_mut().filter(|b| b.key == key) {
                    body.stale = true;
                    cx.notify();
                }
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

impl Focusable for MailWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MailWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let calendar = self.inbox.place == Place::Calendar;
        let contacts = self.inbox.place == Place::Contacts;
        let administering = self.inbox.place == Place::Admin;
        let mail = !calendar && !contacts && !administering;
        if mail {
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
            .on_action(cx.listener(|this, _: &CopyText, _, cx| this.copy_selection(cx)))
            .on_action(cx.listener(|this, _: &SelectAllText, _, cx| this.select_all(cx)))
            .on_action(cx.listener(|this, _: &ToggleAssistant, window, cx| this.toggle_assistant(window, cx)))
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
            .child(self.rail(cx))
            .when(calendar, |root| root.child(self.calendar.clone()))
            .when(contacts, |root| {
                root.when_some(self.contacts.clone(), gpui_kit::ParentElement::child)
            })
            .when(administering, |root| {
                root.when_some(self.admin.clone(), gpui_kit::ParentElement::child)
            })
            .when(mail, |root| {
                root.child(self.sidebar(cx))
                    .child(self.list(cx))
                    .child(self.reader(cx))
                    .when(self.assistant.open, |root| root.child(self.assistant_panel(cx)))
            })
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

#[cfg(test)]
mod tests {
    use pmail_core::{Message, Sender};

    use crate::source::{Draft, Respond};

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
        assert_eq!(
            Draft::answering(&from_list(), Respond::Reply, true).to,
            "lista@example.com"
        );
    }

    #[test]
    fn a_reply_goes_to_the_sender_when_the_message_names_no_other() {
        let m = Message {
            reply_to: String::new(),
            ..from_list()
        };

        assert_eq!(Draft::answering(&m, Respond::Reply, true).to, "ana@example.com");
    }
}
