//! Settings, laid out as Thunderbird's Account Settings: General (the app's own settings), then each account with
//! its pages (the account's own, Server settings, Composition & Addressing), and "Adicionar conta", Thunderbird's
//! Account Setup. Each field has Thunderbird's pt-BR label and default.
//!
//! As in Thunderbird, an account's identity and options are kept when its page is left, the settings close or Enter
//! is pressed, never per keystroke; its server's address, user and password are signed in with before "Salvar"
//! keeps them. The app's settings apply as they change. Whatever signs in (adding an account, saving a server,
//! looking up an address's configuration, removing an account) runs off the UI thread with a waiting note.

mod admin;

use std::sync::Arc;

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::radio::Radio;
use gpui_kit::component::switch::Switch;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, ClickEvent, Context, Div, Entity, EventEmitter, FontWeight, InteractiveElement as _,
    IntoElement, KeyBinding, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window, actions, anchored, deferred, div, px, rgb, rgba,
};
use pmail_store::{Endpoint, Kind, Security};

use crate::agents::{self, Seen};
use crate::icons::icon;
use crate::look;
use crate::organization::Organizations;
use crate::prefs::{Agent, Prefs, Updates};
use crate::source::{Account, AccountServer, Accounts, Failure, NewAccount};

actions!(settings, [CloseSettings]);

/// How many of the agents' last commands "Ver histórico" lists.
const HISTORY: u32 = 50;

pub fn bind_keys(cx: &mut gpui_kit::App) {
    cx.bind_keys([KeyBinding::new("escape", CloseSettings, Some("Settings"))]);
}

/// A page of the settings; an account's pages by its id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    General,
    /// "Agentes": the coding agents that work the mailbox, what they may do and what they did.
    Agents,
    /// "Configurações da conta": the account's name and identity.
    Account(i64),
    /// "Configurações do servidor".
    Server(i64),
    /// "Redação e endereçamento".
    Composition(i64),
    /// "Administração do Exchange": where an Exchange account's organization is reached.
    Admin(i64),
    /// Thunderbird's Account Setup.
    AddAccount,
}

impl Pane {
    const fn account(self) -> Option<i64> {
        match self {
            Self::Account(id) | Self::Server(id) | Self::Composition(id) | Self::Admin(id) => Some(id),
            Self::General | Self::Agents | Self::AddAccount => None,
        }
    }
}

pub enum SettingsEvent {
    /// An app setting changed: the window applies and keeps it.
    Changed(Prefs),
    /// An account was added, changed, removed or reordered: the window reads the accounts again.
    Accounts,
    Close,
}

impl EventEmitter<SettingsEvent> for SettingsView {}

/// How a note under a form reads: grey while it waits, green when it went through, red when not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Wait,
    Good,
    Bad,
}

type Note = Option<(String, Tone)>;

/// Where Account Setup stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The name, address and password are typed, or the configurations found are being chosen from.
    Idle,
    /// "Continuar": the configuration is being looked up.
    Looking,
    /// "Concluído": the server is being signed in to.
    Adding,
    /// Google's sign-in is open in the browser.
    Google,
}

/// A Google sign-in under way: the account it signs in to again, none for a new one, and how to stop it.
struct Signing {
    account: Option<i64>,
    cancel: Box<dyn Fn() + Send + Sync>,
}

/// One IMAP or SMTP server's fields.
struct EndpointFields {
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    security: Security,
    /// Kept from the server loaded: the form has no field for it.
    oauth: bool,
}

/// The fields of a server, for the server page and Account Setup's manual configuration.
struct ServerFields {
    /// Exchange or IMAP; Google has no fields.
    kind: Kind,
    url: Entity<InputState>,
    user: Entity<InputState>,
    incoming: EndpointFields,
    outgoing: EndpointFields,
}

/// Which [`ServerFields`] a control changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Server,
    Add,
}

impl Form {
    const fn prefix(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Add => "add",
        }
    }
}

/// Which of a server's two ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Incoming,
    Outgoing,
}

/// Thunderbird's usual ports, for a form started blank.
const IMAP_PORT: u16 = 993;
const SMTP_PORT: u16 = 465;

pub struct SettingsView {
    pane: Pane,
    accounts: Arc<dyn Accounts>,
    organizations: Arc<dyn Organizations>,
    /// The Administração do Exchange page's state.
    admin: admin::AdminPage,
    prefs: Prefs,
    /// Every account, as [`Accounts::list`] last gave them.
    list: Vec<Account>,
    /// The account the account pages edit, with the options changed on them and not kept yet; its server is always
    /// the kept one.
    draft: Option<Account>,
    name: Entity<InputState>,
    full_name: Entity<InputState>,
    email: Entity<InputState>,
    reply_to: Entity<InputState>,
    organization: Entity<InputState>,
    signature: Entity<TextareaState>,
    minutes: Entity<InputState>,
    server: ServerFields,
    password: Entity<InputState>,
    /// Why the account's last sync failed.
    sync_error: Option<String>,
    /// A server save or a removal is under way.
    busy: bool,
    /// What the account pages last said.
    note: Note,
    /// "Remover a conta" is asking.
    removing: bool,
    signing: Option<Signing>,
    read_seconds: Entity<InputState>,
    add_name: Entity<InputState>,
    add_email: Entity<InputState>,
    add_password: Entity<InputState>,
    step: Step,
    /// What the lookup found, best first; none before "Continuar".
    found: Option<Vec<AccountServer>>,
    chosen: usize,
    /// "Configuração manual" is open.
    manual: bool,
    add_server: ServerFields,
    add_note: Note,
    /// The Agentes page's state.
    agents: AgentsPage,
    focus: gpui_kit::FocusHandle,
    _subscriptions: Vec<Subscription>,
}

/// What Ajustes › Agentes shows and is doing.
#[derive(Default)]
struct AgentsPage {
    /// The agents on this machine, once looked for.
    seen: Option<Vec<Seen>>,
    /// The agent whose plugin is being installed or removed.
    busy: Option<Agent>,
    /// Why installing or removing an agent's plugin failed.
    note: Option<(Agent, String)>,
    /// "Copiar comando" was clicked.
    copied: bool,
    /// What agents did: today's totals by kind and the last commands.
    activity: crate::source::Activity,
    /// "Ver histórico" is open.
    history: bool,
    /// The assistant's agent list is open.
    picking: bool,
}

impl SettingsView {
    pub fn new(
        pane: Pane,
        accounts: Arc<dyn Accounts>,
        organizations: Arc<dyn Organizations>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = input("", window, cx);
        let full_name = input("", window, cx);
        let email = input("", window, cx);
        let reply_to = input("Os destinatários responderão para este outro endereço", window, cx);
        let organization = input("", window, cx);
        let signature = cx.new(|cx| TextareaState::new(window, cx));
        let minutes = input("", window, cx);
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let prefs = accounts.prefs();
        let read_seconds = cx.new(|cx| InputState::new(window, cx).default_value(prefs.read_seconds.to_string()));
        let add_name = input("Seu nome, como os outros o verão", window, cx);
        let add_email = input("seu.nome@exemplo.com", window, cx);
        let add_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let mut subscriptions = vec![
            cx.subscribe(&read_seconds, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(seconds) = whole(&input.read(cx).value())
                {
                    this.change(|p| p.read_seconds = seconds, cx);
                }
            }),
            // A new address needs its configuration looked up again.
            cx.subscribe(&add_email, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && this.step == Step::Idle && this.found.is_some() {
                    this.found = None;
                    this.manual = false;
                    this.add_note = None;
                    cx.notify();
                }
            }),
        ];
        for kept in [&name, &full_name, &email, &reply_to, &organization, &minutes] {
            subscriptions.push(cx.subscribe(kept, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.keep(cx);
                    cx.notify();
                }
            }));
        }
        let server = ServerFields::new(window, cx);
        let add_server = ServerFields::new(window, cx);
        let admin = admin::AdminPage::new(window, cx);
        let mut this = Self {
            pane: Pane::General,
            list: accounts.list(),
            accounts,
            organizations,
            admin,
            prefs,
            draft: None,
            name,
            full_name,
            email,
            reply_to,
            organization,
            signature,
            minutes,
            server,
            password,
            sync_error: None,
            busy: false,
            note: None,
            removing: false,
            signing: None,
            read_seconds,
            add_name,
            add_email,
            add_password,
            step: Step::Idle,
            found: None,
            chosen: 0,
            manual: false,
            add_server,
            add_note: None,
            agents: AgentsPage::default(),
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        this.show(pane, window, cx);
        this
    }

    #[must_use]
    pub fn focus_handle(&self) -> &gpui_kit::FocusHandle {
        &self.focus
    }

    fn stored(&self, id: i64) -> Option<&Account> {
        self.list.iter().find(|a| a.id == id)
    }

    /// Opens `pane` with its account's kept settings; an account that is gone opens the first one, or Account Setup
    /// when there is none.
    fn show(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        let pane = match pane.account() {
            Some(id) if self.stored(id).is_none() => {
                self.list.first().map_or(Pane::AddAccount, |a| Pane::Account(a.id))
            }
            _ => pane,
        };
        self.pane = pane;
        self.note = None;
        self.removing = false;
        if let Some(id) = pane.account() {
            self.load(id, window, cx);
        }
        if pane == Pane::Agents {
            self.look_for_agents(cx);
        }
        if let Pane::Admin(id) = pane {
            self.load_admin(id, window, cx);
        }
        cx.notify();
    }

    /// Looks for the agents and reads their activity, off the UI thread: the agents' own commands answer slowly.
    fn look_for_agents(&mut self, cx: &mut Context<Self>) {
        let accounts = self.accounts.clone();
        cx.spawn(async move |this, cx| {
            let (seen, activity) = cx
                .background_spawn(async move { (accounts.agents(), accounts.activity(HISTORY)) })
                .await;
            this.update(cx, |this, cx| {
                this.agents.seen = Some(seen);
                this.agents.activity = activity;
                cx.notify();
            })
        })
        .detach();
    }

    /// Installs PMail's plugin in `agent`, or removes it, then looks again.
    fn set_agent(&mut self, agent: Agent, install: bool, cx: &mut Context<Self>) {
        if self.agents.busy.is_some() {
            return;
        }
        self.agents.busy = Some(agent);
        self.agents.note = None;
        cx.notify();
        let accounts = self.accounts.clone();
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_spawn(async move { accounts.set_agent(agent, install) })
                .await;
            this.update(cx, |this, cx| {
                this.agents.busy = None;
                if let Err(error) = done {
                    this.agents.note = Some((agent, error));
                }
                this.look_for_agents(cx);
                cx.notify();
            })
        })
        .detach();
    }

    /// Fills the account pages from the kept account.
    fn load(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(account) = self.stored(id).cloned() else {
            return;
        };
        for (field, value) in [
            (&self.name, &account.name),
            (&self.full_name, &account.full_name),
            (&self.email, &account.email),
            (&self.reply_to, &account.reply_to),
            (&self.organization, &account.organization),
        ] {
            field.update(cx, |f, cx| f.set_value(value.clone(), window, cx));
        }
        self.signature
            .update(cx, |f, cx| f.set_value(account.signature.clone(), window, cx));
        self.minutes
            .update(cx, |f, cx| f.set_value(account.check_minutes.to_string(), window, cx));
        self.password.update(cx, |f, cx| {
            f.set_value("", window, cx);
            f.set_placeholder("••••••••", window, cx);
        });
        self.server.load(Some(&account.server), &account.email, window, cx);
        self.sync_error = self.accounts.status(id).error;
        self.draft = Some(account);
    }

    /// The account as its pages show it: the typed identity and the options, over the kept server.
    fn gathered(&self, cx: &gpui_kit::App) -> Option<Account> {
        let mut account = self.draft.clone()?;
        let stored = self.stored(account.id)?;
        let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let name = text(&self.name);
        if !name.is_empty() {
            account.name = name;
        }
        account.full_name = text(&self.full_name);
        account.email = text(&self.email);
        account.reply_to = text(&self.reply_to);
        account.organization = text(&self.organization);
        account.signature = self.signature.read(cx).value().to_string();
        if let Some(minutes) = whole(&self.minutes.read(cx).value()) {
            account.check_minutes = minutes;
        }
        account.server = stored.server.clone();
        account.position = stored.position;
        Some(account)
    }

    /// Keeps what the account pages changed, as Thunderbird does when a page is left: no sign-in, since the server
    /// stays as kept. Whether it went through; when not, the page says why.
    fn keep(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(account) = self.gathered(cx) else {
            return true;
        };
        if self.stored(account.id) == Some(&account) {
            return true;
        }
        match self.accounts.update(&account, None) {
            Ok(()) => {
                self.list = self.accounts.list();
                self.draft = Some(account);
                cx.emit(SettingsEvent::Accounts);
                true
            }
            Err(error) => {
                self.note = Some((error, Tone::Bad));
                cx.notify();
                false
            }
        }
    }

    /// A page of the tree: what was changed on the one left is kept first.
    fn pick(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        if pane == self.pane || self.busy {
            return;
        }
        if self.keep(cx) {
            self.show(pane, window, cx);
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.keep(cx) {
            if let Some(signing) = &self.signing {
                (signing.cancel)();
            }
            cx.emit(SettingsEvent::Close);
        }
    }

    fn change(&mut self, edit: impl FnOnce(&mut Prefs), cx: &mut Context<Self>) {
        let before = self.prefs.clone();
        edit(&mut self.prefs);
        if self.prefs != before {
            cx.emit(SettingsEvent::Changed(self.prefs.clone()));
            cx.notify();
        }
    }

    /// Changes an option of the account being edited; it is kept with the rest.
    fn option(&mut self, edit: impl FnOnce(&mut Account), cx: &mut Context<Self>) {
        if let Some(draft) = &mut self.draft {
            edit(draft);
            cx.notify();
        }
    }

    /// "Mover para cima" (`-1`) or "Mover para baixo" (`1`).
    fn shift(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(id) = self.pane.account() else {
            return;
        };
        let mut ids: Vec<i64> = self.list.iter().map(|a| a.id).collect();
        let Some(from) = ids.iter().position(|a| *a == id) else {
            return;
        };
        let Some(to) = from.checked_add_signed(by).filter(|to| *to < ids.len()) else {
            return;
        };
        ids.swap(from, to);
        match self.accounts.order(&ids) {
            Ok(()) => {
                self.list = self.accounts.list();
                cx.emit(SettingsEvent::Accounts);
            }
            Err(error) => self.note = Some((error, Tone::Bad)),
        }
        cx.notify();
    }

    /// "Remover": forgets the account with its mail, then opens the first one left.
    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.pane.account() else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.removing = false;
        self.note = Some(("Removendo a conta…".into(), Tone::Wait));
        let accounts = self.accounts.clone();
        cx.spawn_in(window, async move |this, cx| {
            let done = cx.background_spawn(async move { accounts.remove(id) }).await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match done {
                    Ok(()) => {
                        this.list = this.accounts.list();
                        this.draft = None;
                        cx.emit(SettingsEvent::Accounts);
                        let next = this.list.first().map_or(Pane::General, |a| Pane::Account(a.id));
                        this.show(next, window, cx);
                    }
                    Err(error) => this.note = Some((error, Tone::Bad)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// "Salvar" on the server page: signs in with the server's fields and the password typed, then keeps them.
    fn save_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(mut account) = self.gathered(cx) else {
            return;
        };
        match self.server.read(cx) {
            Ok(server) => account.server = server,
            Err(error) => {
                self.note = Some((error, Tone::Bad));
                cx.notify();
                return;
            }
        }
        let password = Some(self.password.read(cx).value().to_string()).filter(|p| !p.is_empty());
        self.busy = true;
        self.note = Some(("Conectando ao servidor…".into(), Tone::Wait));
        let accounts = self.accounts.clone();
        cx.spawn_in(window, async move |this, cx| {
            let (done, account) = cx
                .background_spawn(async move {
                    let done = accounts.update(&account, password.as_deref());
                    (done, account)
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match done {
                    Ok(()) => {
                        this.list = this.accounts.list();
                        this.draft = Some(account);
                        this.password.update(cx, |f, cx| f.set_value("", window, cx));
                        this.note = Some(("Configurações do servidor salvas.".into(), Tone::Good));
                        cx.emit(SettingsEvent::Accounts);
                    }
                    Err(error) => this.note = Some((error, Tone::Bad)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// "Verificar agora".
    fn sync_now(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.pane.account() {
            self.accounts.sync_now(id);
            self.note = Some(("Verificando novas mensagens…".into(), Tone::Wait));
            cx.notify();
        }
    }

    /// Opens Google's sign-in in the browser and waits for it: for a new account, or `account` again.
    fn google(&mut self, account: Option<i64>, window: &mut Window, cx: &mut Context<Self>) {
        if self.signing.is_some() {
            return;
        }
        let begun = if let Some(a) = account.and_then(|id| self.stored(id)) {
            self.accounts.google_begin(&a.name, &a.full_name, &a.email, account)
        } else {
            let address = self.add_email.read(cx).value().trim().to_owned();
            let full_name = self.add_name.read(cx).value().trim().to_owned();
            self.accounts.google_begin(&address, &full_name, &address, None)
        };
        let waiting = Some(("Aguardando o login no navegador…".to_owned(), Tone::Wait));
        let sign_in = match begun {
            Ok(sign_in) => sign_in,
            Err(error) => {
                self.say(account, Some((error, Tone::Bad)));
                cx.notify();
                return;
            }
        };
        cx.open_url(&sign_in.url);
        self.signing = Some(Signing {
            account,
            cancel: sign_in.cancel,
        });
        if account.is_none() {
            self.step = Step::Google;
        }
        self.say(account, waiting);
        let done = sign_in.done;
        cx.spawn_in(window, async move |this, cx| {
            let done = cx.background_spawn(done).await;
            this.update_in(cx, |this, window, cx| {
                this.signing = None;
                match (done, account) {
                    (Ok(id), None) => this.added(id, window, cx),
                    (Ok(_), Some(_)) => {
                        this.list = this.accounts.list();
                        this.note = Some(("Login com o Google concluído.".into(), Tone::Good));
                        cx.emit(SettingsEvent::Accounts);
                    }
                    (Err(error), _) => {
                        this.step = Step::Idle;
                        this.say(account, Some((error, Tone::Bad)));
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// Puts a note on the server page for an account, or on Account Setup.
    fn say(&mut self, account: Option<i64>, note: Note) {
        if account.is_some() {
            self.note = note;
        } else {
            self.add_note = note;
        }
    }

    /// "Cancelar" while the browser is open: the wait ends with the cancellation.
    fn cancel_google(&mut self, cx: &mut Context<Self>) {
        if let Some(signing) = &self.signing {
            (signing.cancel)();
        }
        cx.notify();
    }

    /// "Continuar": looks up the address's configuration, as Thunderbird's Account Setup does.
    fn look_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step != Step::Idle {
            return;
        }
        let email = self.add_email.read(cx).value().trim().to_owned();
        if !valid(&email) {
            self.add_note = Some(("Informe um endereço de email válido.".into(), Tone::Bad));
            cx.notify();
            return;
        }
        let password = self.add_password.read(cx).value().to_string();
        self.step = Step::Looking;
        self.found = None;
        self.manual = false;
        self.add_note = Some(("Procurando a configuração…".into(), Tone::Wait));
        let accounts = self.accounts.clone();
        cx.spawn_in(window, async move |this, cx| {
            let found = cx
                .background_spawn(async move { accounts.detect(&email, &password) })
                .await;
            this.update_in(cx, |this, _, cx| {
                this.step = Step::Idle;
                this.chosen = 0;
                match found {
                    Ok(found) if !found.is_empty() => {
                        this.add_note = None;
                        this.found = Some(found);
                    }
                    Ok(_) => {
                        this.add_note = Some((
                            "O PMail não encontrou as configurações da sua conta de email.".into(),
                            Tone::Bad,
                        ));
                        this.found = Some(Vec::new());
                    }
                    Err(error) => {
                        this.add_note = Some((error, Tone::Bad));
                        this.found = Some(Vec::new());
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// "Configurar manualmente": the fields, filled from the configuration chosen.
    fn open_manual(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let email = self.add_email.read(cx).value().trim().to_owned();
        let chosen = self
            .found
            .as_ref()
            .and_then(|found| found.get(self.chosen))
            .filter(|server| **server != AccountServer::Google)
            .cloned();
        self.add_server.load(chosen.as_ref(), &email, window, cx);
        self.manual = true;
        cx.notify();
    }

    /// The configuration "Concluído" adds: the manual fields when open, else the one chosen.
    fn configured(&self, cx: &gpui_kit::App) -> Result<AccountServer, Failure> {
        if self.manual {
            return self.add_server.read(cx);
        }
        self.found
            .as_ref()
            .and_then(|found| found.get(self.chosen))
            .cloned()
            .ok_or_else(|| "Escolha uma configuração ou configure manualmente.".to_owned())
    }

    /// "Concluído": signs in to the server and keeps the account, named after its address as Thunderbird names it.
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step != Step::Idle {
            return;
        }
        let server = match self.configured(cx) {
            Ok(server) => server,
            Err(error) => {
                self.add_note = Some((error, Tone::Bad));
                cx.notify();
                return;
            }
        };
        let email = self.add_email.read(cx).value().trim().to_owned();
        let new = NewAccount {
            name: email.clone(),
            full_name: self.add_name.read(cx).value().trim().to_owned(),
            email,
            server,
        };
        let password = self.add_password.read(cx).value().to_string();
        self.step = Step::Adding;
        self.add_note = Some(("Verificando a senha…".into(), Tone::Wait));
        let accounts = self.accounts.clone();
        cx.spawn_in(window, async move |this, cx| {
            let done = cx.background_spawn(async move { accounts.add(&new, &password) }).await;
            this.update_in(cx, |this, window, cx| {
                this.step = Step::Idle;
                match done {
                    Ok(id) => this.added(id, window, cx),
                    Err(error) => this.add_note = Some((error, Tone::Bad)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// The account was added: Account Setup starts over and the account's page opens.
    fn added(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.step = Step::Idle;
        self.found = None;
        self.manual = false;
        self.add_note = None;
        for field in [&self.add_name, &self.add_email, &self.add_password] {
            field.update(cx, |f, cx| f.set_value("", window, cx));
        }
        self.list = self.accounts.list();
        cx.emit(SettingsEvent::Accounts);
        self.show(Pane::Account(id), window, cx);
    }

    fn form(&mut self, form: Form) -> &mut ServerFields {
        match form {
            Form::Server => &mut self.server,
            Form::Add => &mut self.add_server,
        }
    }

    fn title(&self) -> String {
        let name = |id: i64| self.stored(id).map_or_else(String::new, |a| a.name.clone());
        match self.pane {
            Pane::General => "Geral".into(),
            Pane::Agents => "Agentes".into(),
            Pane::Account(id) => format!("Configurações da conta - {}", name(id)),
            Pane::Server(_) => "Configurações do servidor".into(),
            Pane::Composition(_) => "Redação e endereçamento".into(),
            Pane::Admin(_) => "Administração do Exchange".into(),
            Pane::AddAccount => "Configurar uma conta de email existente".into(),
        }
    }

    fn tree(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |id: SharedString, pane: Pane, cx: &mut Context<Self>| {
            look::side_row(id, self.pane == pane)
                .text_size(px(13.5))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.pick(pane, window, cx)))
        };
        let mut accounts = Vec::new();
        for account in &self.list {
            let id = account.id;
            accounts.push(
                item(format!("settings-account-{id}").into(), Pane::Account(id), cx)
                    .aria_label(account.name.clone())
                    .child(
                        div()
                            .size(px(10.))
                            .rounded_full()
                            .bg(rgb(look::account_dot(&account.name))),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(account.name.clone()))
                    .into_any_element(),
            );
            accounts.push(
                item(format!("settings-server-{id}").into(), Pane::Server(id), cx)
                    .pl(px(34.))
                    .text_size(px(13.))
                    .child("Configurações do servidor")
                    .into_any_element(),
            );
            accounts.push(
                item(format!("settings-composition-{id}").into(), Pane::Composition(id), cx)
                    .pl(px(34.))
                    .text_size(px(13.))
                    .child("Redação e endereçamento")
                    .into_any_element(),
            );
            if account.kind() == Kind::Exchange {
                accounts.push(
                    item(format!("settings-admin-{id}").into(), Pane::Admin(id), cx)
                        .pl(px(34.))
                        .text_size(px(13.))
                        .aria_label("Administração do Exchange")
                        .child("Administração do Exchange")
                        .into_any_element(),
                );
            }
        }
        look::glass_panel(250.)
            // The settings' tree has no edge of its own.
            .border_0()
            .id("settings-tree")
            .m(px(10.))
            .overflow_y_scroll()
            .child(look::panel_heading("Configurações"))
            .child(
                item("settings-general".into(), Pane::General, cx)
                    .child(icon("gear", 0x64748b, 16.))
                    .child("Geral"),
            )
            .child(
                item("settings-agents".into(), Pane::Agents, cx)
                    .child(icon("sparkle", 0x64748b, 16.))
                    .child("Agentes"),
            )
            .child(look::panel_heading("Contas"))
            .children(accounts)
            .child(
                item("settings-add-account".into(), Pane::AddAccount, cx)
                    .mt(px(8.))
                    .text_color(rgb(look::LABEL))
                    .child(icon("plus", 0x64748b, 14.))
                    .child("Adicionar conta"),
            )
    }

    fn general(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.prefs;
        let (auto_read, read_delay) = (p.auto_read, p.read_delay);
        div()
            .flex()
            .flex_col()
            .child(section("Leitura e exibição"))
            .child(check(
                "settings-auto-read",
                "Marcar automaticamente mensagens como lidas",
                auto_read,
                cx.listener(|this, on: &bool, _, cx| this.change(|p| p.auto_read = *on, cx)),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .pl(px(26.))
                    .when(!auto_read, |d| d.opacity(0.45))
                    .child(
                        Radio::new("settings-read-now")
                            .label("Ao exibir")
                            .checked(!read_delay)
                            .disabled(!auto_read)
                            .on_click(cx.listener(|this, _: &bool, _, cx| this.change(|p| p.read_delay = false, cx))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                Radio::new("settings-read-delay")
                                    .label("Após exibir por")
                                    .checked(read_delay)
                                    .disabled(!auto_read)
                                    .on_click(
                                        cx.listener(|this, _: &bool, _, cx| this.change(|p| p.read_delay = true, cx)),
                                    ),
                            )
                            .child(number(&self.read_seconds, "settings-read-seconds"))
                            .child("segundos"),
                    ),
            )
            .child(section("Redação"))
            .child(check(
                "settings-confirm-send",
                "Confirmar ao usar um atalho do teclado para enviar mensagens",
                p.confirm_send,
                cx.listener(|this, on: &bool, _, cx| this.change(|p| p.confirm_send = *on, cx)),
            ))
            .child(section("Integração com o sistema"))
            .child(check(
                "settings-keep-in-tray",
                "Ao fechar a janela, manter o PMail na bandeja avisando de mensagens novas",
                p.desktop.keep_in_tray,
                cx.listener(|this, on: &bool, _, cx| this.change(|p| p.desktop.keep_in_tray = *on, cx)),
            ))
            .child(check(
                "settings-start-at-login",
                "Iniciar o PMail na bandeja ao entrar no sistema",
                p.desktop.start_at_login,
                cx.listener(|this, on: &bool, _, cx| this.change(|p| p.desktop.start_at_login = *on, cx)),
            ))
            .child(section("Atualizações do PMail"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        Radio::new("settings-update-auto")
                            .label("Instalar atualizações automaticamente (recomendado)")
                            .checked(p.updates == Updates::Install)
                            .on_click(
                                cx.listener(|this, _: &bool, _, cx| this.change(|p| p.updates = Updates::Install, cx)),
                            ),
                    )
                    .child(
                        Radio::new("settings-update-ask")
                            .label("Verificar atualizações, mas deixar você escolher se quer instalar")
                            .checked(p.updates == Updates::Ask)
                            .on_click(
                                cx.listener(|this, _: &bool, _, cx| this.change(|p| p.updates = Updates::Ask, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn agents_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.prefs.agents;
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .text_color(rgb(look::LABEL))
                    .child("Deixe o Claude Code, o Codex ou o Antigravity ler e organizar seu e-mail pelo PMail."),
            )
            .child(section("Agentes nesta máquina"))
            .child(self.agents_card(cx))
            .child(section("Permissões"))
            .child(card(vec![
                switch_row(
                    "settings-agents-send",
                    "Agentes podem enviar e-mail",
                    "Desligado: “enviar” vira rascunho para você conferir",
                    p.send,
                    cx.listener(|this, on: &bool, _, cx| this.change(|p| p.agents.send = *on, cx)),
                ),
                switch_row(
                    "settings-agents-move",
                    "Agentes podem mover e apagar",
                    "Apagar sempre vai para a Lixeira",
                    p.move_delete,
                    cx.listener(|this, on: &bool, _, cx| this.change(|p| p.agents.move_delete = *on, cx)),
                ),
                switch_row(
                    "settings-agents-admin",
                    "Agentes podem administrar o Exchange e o AD",
                    "Grupos, caixas, usuários e senhas pelo “pmail admin”, com o seu acesso de administrador",
                    p.admin,
                    cx.listener(|this, on: &bool, _, cx| this.change(|p| p.agents.admin = *on, cx)),
                ),
            ]))
            .child(section("Assistente da janela"))
            .child(card(vec![self.assistant_row(cx), self.activity_row(cx)]))
            .into_any_element()
    }

    /// The agents found, each with its plugin's state, then the command for any other agent.
    fn agents_card(&self, cx: &mut Context<Self>) -> Div {
        let mut rows: Vec<AnyElement> = match &self.agents.seen {
            None => vec![
                card_row()
                    .text_color(rgb(look::MUTED))
                    .child("Procurando os agentes…")
                    .into_any_element(),
            ],
            Some(seen) => seen.iter().map(|seen| self.agent_row(seen, cx)).collect(),
        };
        rows.push(
            agent_line(
                "?",
                0xb6bfcf,
                "Outro agente",
                "Comando para instalar manualmente".into(),
            )
            .child(
                look::plain_button(
                    "agent-other-copy",
                    if self.agents.copied {
                        "Copiado"
                    } else {
                        "Copiar comando"
                    },
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(agents::OTHER.to_owned()));
                    this.agents.copied = true;
                    cx.notify();
                })),
            )
            .into_any_element(),
        );
        card(rows)
    }

    /// Which agent the window's assistant runs, picked from a list.
    fn assistant_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let picker = self.agents.picking.then(|| {
            let items = [(Agent::Claude, "claude"), (Agent::Codex, "codex")].map(|(agent, key)| {
                look::menu_item(
                    SharedString::from(format!("settings-assistant-{key}")),
                    agents::name(agent),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.agents.picking = false;
                    this.change(|p| p.agents.assistant = agent, cx);
                    cx.notify();
                }))
            });
            div().relative().h_0().child(
                deferred(
                    anchored().snap_to_window_with_margin(px(8.)).child(
                        look::menu("settings-assistant-menu")
                            .children(items)
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                this.agents.picking = false;
                                cx.notify();
                            })),
                    ),
                )
                .with_priority(1),
            )
        });
        card_row()
            .child(div().flex_1().child("Agente usado no painel ✦"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        look::plain_button("settings-assistant", agents::name(self.prefs.agents.assistant))
                            .gap(px(6.))
                            .child(icon("chevron", look::MUTED, 12.))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.agents.picking = !this.agents.picking;
                                cx.notify();
                            })),
                    )
                    .children(picker),
            )
            .into_any_element()
    }

    /// Today's activity of the agents, and the history of their commands under it when open.
    fn activity_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let (totals, last) = &self.agents.activity;
        let history = last.iter().enumerate().map(|(n, done)| {
            let when = chrono::DateTime::from_timestamp(done.at, 0).map_or_else(String::new, |at| {
                at.with_timezone(&chrono::Local).format("%d/%m %H:%M").to_string()
            });
            let line = format!("{when}  pmail {}", done.line);
            div()
                .id(SharedString::from(format!("agents-history-{n}")))
                .test_support()
                .aria_label(line.clone())
                .py(px(2.))
                .font_family(look::MONO)
                .text_size(px(12.))
                .text_color(rgb(look::LABEL))
                .truncate()
                .child(line)
        });
        div()
            .flex()
            .flex_col()
            .child(
                card_row()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child("Atividade dos agentes")
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(look::MUTED))
                                    .child(text_of("agents-today", agents::today(totals))),
                            ),
                    )
                    .child(
                        look::plain_button(
                            "agents-history",
                            if self.agents.history {
                                "Ocultar histórico"
                            } else {
                                "Ver histórico"
                            },
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.agents.history = !this.agents.history;
                            cx.notify();
                        })),
                    ),
            )
            .when(self.agents.history, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .px(px(16.))
                        .pb(px(12.))
                        .when(last.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(look::MUTED))
                                    .child("Nenhum comando de agente ainda"),
                            )
                        })
                        .children(history),
                )
            })
            .into_any_element()
    }

    /// An agent's row: what it is, whether PMail's plugin is in it, and the button that installs or removes it.
    fn agent_row(&self, seen: &Seen, cx: &mut Context<Self>) -> AnyElement {
        let agent = seen.agent;
        let (key, letter, tile, install) = match agent {
            Agent::Claude => ("claude", "C", 0xd97757, "Instalar plugin"),
            Agent::Codex => ("codex", "X", 0x111111, "Instalar plugin"),
            Agent::Antigravity => ("antigravity", "A", 0x4c7df0, "Instalar skill"),
        };
        let (state, detail) = match (&seen.plugin, seen.found, agent) {
            (Some(version), _, Agent::Antigravity) => ("Conectado", format!("Skill PMail {version} instalada")),
            (Some(version), _, _) => (
                "Conectado",
                format!("Plugin PMail {version} instalado pelo marketplace"),
            ),
            (None, true, Agent::Claude) => ("Encontrado", "Encontrado em ~/.claude".to_owned()),
            (None, true, Agent::Codex) => ("Encontrado", "Encontrado em ~/.codex".to_owned()),
            (None, true, Agent::Antigravity) => ("Encontrado", "Encontrado; instala a skill PMail".to_owned()),
            (None, false, _) => (
                "Não encontrado nesta máquina",
                "Não encontrado nesta máquina".to_owned(),
            ),
        };
        let busy = self.agents.busy == Some(agent);
        let marker = div()
            .id(SharedString::from(format!("agent-{key}-state")))
            .test_support()
            .aria_label(state);
        let action: AnyElement = if busy {
            div()
                .text_color(rgb(look::MUTED))
                .child(if seen.plugin.is_some() {
                    "Removendo…"
                } else {
                    "Instalando…"
                })
                .into_any_element()
        } else if seen.plugin.is_some() {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(div().text_size(px(12.5)).text_color(rgb(0x15803d)).child("✓ Conectado"))
                .child(
                    look::plain_button(SharedString::from(format!("agent-{key}-remove")), "Remover")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_agent(agent, false, cx))),
                )
                .into_any_element()
        } else if seen.found {
            look::accent_button(SharedString::from(format!("agent-{key}-install")), install)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_agent(agent, true, cx)))
                .into_any_element()
        } else {
            div().into_any_element()
        };
        let failed = self
            .agents
            .note
            .as_ref()
            .filter(|(which, _)| *which == agent)
            .map(|(_, why)| why.clone());
        div()
            .flex()
            .flex_col()
            .child(
                agent_line(letter, tile, agents::name(agent), detail)
                    .when(!seen.found, |row| row.opacity(0.55))
                    .child(marker)
                    .child(action),
            )
            .when_some(failed, |d, why| {
                d.child(
                    div()
                        .pb(px(10.))
                        .child(note("agent-note", format!("Não deu certo: {why}"), Tone::Bad, 62.)),
                )
            })
            .into_any_element()
    }

    fn account(&self, id: i64, cx: &mut Context<Self>) -> AnyElement {
        let place = self.list.iter().position(|a| a.id == id).unwrap_or_default();
        let last = place + 1 >= self.list.len();
        div()
            .flex()
            .flex_col()
            .when_some(self.sync_error.clone(), |page, error| {
                page.child(note(
                    "account-status",
                    format!("Última sincronização falhou: {error}"),
                    Tone::Bad,
                    0.,
                ))
            })
            .child(line("Nome da conta:", look::field(&self.name, "settings-name")))
            .child(section("Identidade padrão"))
            .child(div().pb(px(6.)).text_size(px(12.5)).text_color(rgb(look::MUTED)).child(
                "Cada conta tem uma identidade, que é a informação que outras pessoas veem quando leem suas mensagens.",
            ))
            .child(line("Seu nome:", look::field(&self.full_name, "settings-full-name")))
            .child(line("Endereço de email:", look::field(&self.email, "settings-email")))
            .child(line(
                "Endereço para resposta:",
                look::field(&self.reply_to, "settings-reply-to"),
            ))
            .child(line(
                "Organização:",
                look::field(&self.organization, "settings-organization"),
            ))
            .child(
                look::form_row(
                    "Texto da assinatura:",
                    div()
                        .id("settings-signature")
                        .test_support()
                        .aria_label("Texto da assinatura")
                        .h(px(120.))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(rgba(0x14285029))
                        .p(px(4.))
                        .child(Textarea::new(&self.signature).appearance(false).h_full()),
                    LABELS,
                    true,
                )
                .py(px(6.)),
            )
            .child(section("Ações de conta"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(place > 0, |row| {
                        row.child(
                            look::plain_button("account-up", "Mover para cima")
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.shift(-1, cx))),
                        )
                    })
                    .when(!last, |row| {
                        row.child(
                            look::plain_button("account-down", "Mover para baixo")
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.shift(1, cx))),
                        )
                    })
                    .child(
                        look::plain_button("account-remove", "Remover conta").on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.removing = true;
                                cx.notify();
                            },
                        )),
                    ),
            )
            .when_some(self.note.clone(), |page, (text, tone)| {
                page.child(note("account-note", text, tone, 0.))
            })
            .into_any_element()
    }

    /// Thunderbird's "Remover conta e dados", over the page.
    fn remove_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self
            .pane
            .account()
            .and_then(|id| self.stored(id))
            .map_or_else(String::new, |a| a.name.clone());
        div()
            .id("remove-confirm-shade")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x0f172a33))
            .occlude()
            .child(
                div()
                    .id("remove-confirm")
                    .test_support()
                    .aria_label("Remover conta e dados")
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .w(px(460.))
                    .p(px(22.))
                    .rounded(px(18.))
                    .bg(rgb(0xffffff))
                    .shadow(vec![look::shadow(18., 50., -12., 0x0f286480)])
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child("Remover conta e dados"),
                    )
                    .child(
                        div()
                            .text_color(rgb(look::SLATE))
                            .child(format!("Tem certeza de que deseja remover a conta “{name}”?")),
                    )
                    .child(div().text_size(px(12.5)).text_color(rgb(look::MUTED)).child(
                        "Remove as informações e as configurações desta conta, a senha guardada e todas as mensagens e \
                         pastas dela do seu disco local. Suas mensagens e pastas continuam guardadas no servidor.",
                    ))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .pt(px(8.))
                            .child(
                                look::plain_button("remove-confirm-no", "Cancelar").on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.removing = false;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                look::accent_button("remove-confirm-yes", "Remover")
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.remove(window, cx))),
                            ),
                    ),
            )
    }

    fn server_page(&self, id: i64, cx: &mut Context<Self>) -> AnyElement {
        let Some(account) = self.draft.as_ref().filter(|a| a.id == id) else {
            return div().into_any_element();
        };
        let (check_new, delete_now) = (account.check_new, account.delete_now);
        let google = account.server == AccountServer::Google;
        let waiting = self.signing.as_ref().is_some_and(|s| s.account == Some(id));
        let page = div().flex().flex_col();
        let page = if google {
            page.child(line(
                "Tipo de servidor:",
                div().child("Google (IMAP, SMTP e Google Agenda)"),
            ))
            .child(line(
                "Conta:",
                text_of("server-google-user", format!("Conectada como {}", account.email)),
            ))
            .child(line("Método de autenticação:", div().child("OAuth2")))
            .child(buttons().map(|row| {
                if waiting {
                    row.child(
                        look::plain_button("server-google-cancel", "Cancelar")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_google(cx))),
                    )
                } else {
                    row.child(
                        look::accent_button("server-google-again", "Entrar de novo com o Google").on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| this.google(Some(id), window, cx)),
                        ),
                    )
                }
            }))
        } else {
            self.server_fields(Form::Server, cx)
                .child(line("Senha:", look::field(&self.password, "server-password")))
                .child(
                    buttons().child(
                        look::accent_button("server-save", "Salvar")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.save_server(window, cx))),
                    ),
                )
        };
        page.when_some(self.note.clone(), |page, (text, tone)| {
            page.child(note("server-note", text, tone, 224.))
        })
        .child(section("Configurações do servidor"))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(check(
                    "server-check-new",
                    "Verificar novas mensagens a cada",
                    check_new,
                    cx.listener(|this, on: &bool, _, cx| this.option(|a| a.check_new = *on, cx)),
                ))
                .child(number(&self.minutes, "server-minutes"))
                .child("minutos")
                .child(div().flex_1())
                .child(
                    look::plain_button("server-sync", "Verificar agora")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.sync_now(cx))),
                ),
        )
        .child(section("Ao excluir uma mensagem:"))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            Radio::new("server-delete-trash")
                                .label("Movê-la para esta pasta:")
                                .checked(!delete_now)
                                .on_click(
                                    cx.listener(|this, _: &bool, _, cx| this.option(|a| a.delete_now = false, cx)),
                                ),
                        )
                        .child(div().font_weight(FontWeight::SEMIBOLD).child("Lixeira")),
                )
                .child(
                    Radio::new("server-delete-now")
                        .label("Removê-la imediatamente")
                        .checked(delete_now)
                        .on_click(cx.listener(|this, _: &bool, _, cx| this.option(|a| a.delete_now = true, cx))),
                ),
        )
        .into_any_element()
    }

    /// A server's fields by its kind, with ids under `form`'s prefix.
    fn server_fields(&self, form: Form, cx: &mut Context<Self>) -> gpui_kit::Div {
        let fields = match form {
            Form::Server => &self.server,
            Form::Add => &self.add_server,
        };
        let p = form.prefix();
        let id = |name: &str| SharedString::from(format!("{p}-{name}"));
        let page = div().flex().flex_col();
        match fields.kind {
            Kind::Exchange => page
                .child(line(
                    "Tipo de servidor:",
                    div().child("Servidor de email Microsoft Exchange"),
                ))
                .child(line("Endereço do EWS:", look::field(&fields.url, id("url"))))
                .child(line("Nome de usuário:", look::field(&fields.user, id("user")))),
            Kind::Imap => {
                let end = |end: End, fields: &EndpointFields, cx: &mut Context<Self>| {
                    let tag = match end {
                        End::Incoming => "in",
                        End::Outgoing => "out",
                    };
                    let radio = |value: Security, label: &'static str, name: &str, cx: &mut Context<Self>| {
                        Radio::new(id(&format!("{tag}-{name}")))
                            .label(label)
                            .checked(fields.security == value)
                            .on_click(cx.listener(move |this, _: &bool, _, cx| {
                                let fields = this.form(form);
                                match end {
                                    End::Incoming => fields.incoming.security = value,
                                    End::Outgoing => fields.outgoing.security = value,
                                }
                                cx.notify();
                            }))
                    };
                    div()
                        .flex()
                        .flex_col()
                        .child(line(
                            "Nome do servidor:",
                            look::field(&fields.host, id(&format!("{tag}-host"))),
                        ))
                        .child(line("Porta:", number(&fields.port, id(&format!("{tag}-port")))))
                        .child(line(
                            "Segurança da conexão:",
                            div()
                                .flex()
                                .items_center()
                                .gap(px(14.))
                                .child(radio(Security::Tls, "SSL/TLS", "tls", cx))
                                .child(radio(Security::StartTls, "STARTTLS", "starttls", cx))
                                .child(radio(Security::Plain, "Nenhuma", "plain", cx)),
                        ))
                        .child(line(
                            "Nome de usuário:",
                            look::field(&fields.user, id(&format!("{tag}-user"))),
                        ))
                };
                page.child(section("Servidor de recebimento (IMAP)"))
                    .child(end(End::Incoming, &fields.incoming, cx))
                    .child(section("Servidor de envio (SMTP)"))
                    .child(end(End::Outgoing, &fields.outgoing, cx))
            }
            Kind::Google => page,
        }
    }

    fn composition(&self, cx: &mut Context<Self>) -> AnyElement {
        let (replies, forwards) = self
            .draft
            .as_ref()
            .map_or((false, false), |a| (a.sign_replies, a.sign_forwards));
        div()
            .flex()
            .flex_col()
            .child(section("Redação"))
            .child(check(
                "settings-sign-replies",
                "Incluir a assinatura nas respostas",
                replies,
                cx.listener(|this, on: &bool, _, cx| this.option(|a| a.sign_replies = *on, cx)),
            ))
            .child(check(
                "settings-sign-forwards",
                "Incluir a assinatura nas mensagens encaminhadas",
                forwards,
                cx.listener(|this, on: &bool, _, cx| this.option(|a| a.sign_forwards = *on, cx)),
            ))
            .when_some(self.note.clone(), |page, (text, tone)| {
                page.child(note("account-note", text, tone, 0.))
            })
            .into_any_element()
    }

    fn add_account(&self, cx: &mut Context<Self>) -> AnyElement {
        let step = self.step;
        let chosen = self.found.as_ref().and_then(|found| found.get(self.chosen));
        let google = !self.manual && chosen == Some(&AccountServer::Google);
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .pb(px(10.))
                    .text_size(px(12.5))
                    .text_color(rgb(look::MUTED))
                    .child("Para usar o seu endereço de email atual, preencha suas credenciais."),
            )
            .child(line("Seu nome completo:", look::field(&self.add_name, "add-name")))
            .child(line("Endereço de email:", look::field(&self.add_email, "add-email")))
            .child(line("Senha:", look::field(&self.add_password, "add-password")))
            .when(self.found.is_none(), |page| {
                page.child(
                    buttons().child(
                        look::accent_button("add-continue", "Continuar")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.look_up(window, cx))),
                    ),
                )
            })
            .when_some(
                self.found.as_ref().filter(|found| !found.is_empty() && !self.manual),
                |page, found| page.child(self.choices(found, cx)),
            )
            .when(self.manual, |page| {
                page.child(section("Configuração manual")).child(self.manual_view(cx))
            })
            .when(self.found.is_some(), |page| {
                page.child(buttons().map(|row| {
                    match step {
                        Step::Google => row.child(
                            look::plain_button("add-cancel", "Cancelar")
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_google(cx))),
                        ),
                        Step::Looking | Step::Adding => row,
                        Step::Idle => row
                            .when(!self.manual, |row| {
                                row.child(look::plain_button("add-manual", "Configurar manualmente").on_click(
                                    cx.listener(|this, _: &ClickEvent, window, cx| this.open_manual(window, cx)),
                                ))
                            })
                            .when(google, |row| {
                                row.child(look::accent_button("add-google", "Entrar com o Google").on_click(
                                    cx.listener(|this, _: &ClickEvent, window, cx| this.google(None, window, cx)),
                                ))
                            })
                            .when(!google && (self.manual || chosen.is_some()), |row| {
                                row.child(
                                    look::accent_button("add-done", "Concluído")
                                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.add(window, cx))),
                                )
                            }),
                    }
                }))
            })
            .when_some(self.add_note.clone(), |page, (text, tone)| {
                page.child(note("add-note", text, tone, 224.))
            })
            .into_any_element()
    }

    /// "Configurações disponíveis": what the lookup found, the first chosen.
    fn choices(&self, found: &[AccountServer], cx: &mut Context<Self>) -> impl IntoElement {
        let rows = found.iter().enumerate().map(|(i, server)| {
            let text = summary(server);
            div()
                .id(SharedString::from(format!("add-choice-{i}")))
                .test_support()
                .aria_label(text.clone())
                .flex()
                .items_center()
                .gap(px(8.))
                .py(px(6.))
                .px(px(10.))
                .rounded(px(10.))
                .cursor_pointer()
                .when(i == self.chosen, |row| row.bg(rgba(0x2f6bff14)))
                .hover(|row| row.bg(rgba(0x2f6bff0d)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.chosen = i;
                    cx.notify();
                }))
                .child(Radio::new(SharedString::from(format!("add-pick-{i}"))).checked(i == self.chosen))
                .child(div().font_family(look::MONO).text_size(px(12.5)).child(text))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .mt(px(12.))
            .ml(px(224.))
            .p(px(10.))
            .rounded(px(12.))
            .border_1()
            .border_color(rgba(0x14285029))
            .child(
                div()
                    .pb(px(4.))
                    .px(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if found.len() == 1 {
                        "Configuração disponível"
                    } else {
                        "Configurações disponíveis"
                    }),
            )
            .children(rows)
    }

    /// The protocol and the server's fields.
    fn manual_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let kind = self.add_server.kind;
        let protocol = |value: Kind, label: &'static str, id: &'static str, cx: &mut Context<Self>| {
            Radio::new(id)
                .label(label)
                .checked(kind == value)
                .on_click(cx.listener(move |this, _: &bool, _, cx| {
                    this.add_server.kind = value;
                    cx.notify();
                }))
        };
        div()
            .flex()
            .flex_col()
            .child(line(
                "Protocolo:",
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(protocol(Kind::Imap, "IMAP", "add-kind-imap", cx))
                    .child(protocol(Kind::Exchange, "Exchange", "add-kind-exchange", cx)),
            ))
            .child(self.server_fields(Form::Add, cx))
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = match self.pane {
            Pane::General => self.general(cx),
            Pane::Agents => self.agents_page(cx),
            Pane::Account(id) => self.account(id, cx),
            Pane::Server(id) => self.server_page(id, cx),
            Pane::Composition(_) => self.composition(cx),
            Pane::Admin(id) => self.admin_page(id, cx),
            Pane::AddAccount => self.add_account(cx),
        };
        let title = self.title();
        div()
            .id("settings")
            .key_context("Settings")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &CloseSettings, _, cx| this.close(cx)))
            .absolute()
            .inset_0()
            .flex()
            .font_family(look::TEXT)
            .text_color(rgb(look::INK))
            .text_size(px(13.5))
            .bg(gpui_kit::linear_gradient(
                160.,
                gpui_kit::linear_color_stop(rgb(0xd5e3fd), 0.),
                gpui_kit::linear_color_stop(rgb(0xeaf1fb), 0.55),
            ))
            // Clicks stop here: the mail window under it stays as it was.
            .occlude()
            .child(self.tree(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .my(px(10.))
                    .mr(px(10.))
                    .rounded(px(18.))
                    .bg(rgb(0xffffff))
                    .shadow(vec![look::shadow(8., 24., -10., 0x1e3c8247)])
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .pt(px(16.))
                            .pr(px(16.))
                            .pb(px(8.))
                            .pl(px(28.))
                            .child(
                                div()
                                    .id("settings-title")
                                    .test_support()
                                    .aria_label(title.clone())
                                    .flex_1()
                                    .text_size(px(20.))
                                    .font_weight(FontWeight::BOLD)
                                    .child(title),
                            )
                            .child(
                                look::capsule().child(
                                    look::capsule_button("settings-close", "close", "Fechar")
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .id("settings-page")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(px(28.))
                            .pb(px(28.))
                            .child(div().max_w(px(720.)).child(page)),
                    ),
            )
            .when(self.removing, |sheet| sheet.child(self.remove_view(cx)))
    }
}

impl ServerFields {
    fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        let end = |window: &mut Window, cx: &mut Context<SettingsView>| EndpointFields {
            host: input("", window, cx),
            port: input("", window, cx),
            user: input("", window, cx),
            security: Security::Tls,
            oauth: false,
        };
        Self {
            kind: Kind::Imap,
            url: input("https://mail.empresa.com/EWS/Exchange.asmx", window, cx),
            user: input("DOMÍNIO\\usuário", window, cx),
            incoming: end(window, cx),
            outgoing: end(window, cx),
        }
    }

    /// Fills the fields from `server`; none starts an IMAP server with Thunderbird's usual ports, signed in to as
    /// the address, and an Exchange login left to type.
    fn load(&mut self, server: Option<&AccountServer>, email: &str, window: &mut Window, cx: &mut gpui_kit::App) {
        let blank = |port: u16| Endpoint {
            host: String::new(),
            port,
            security: Security::Tls,
            username: email.to_owned(),
            oauth: false,
        };
        let (kind, url, user, incoming, outgoing) = match server {
            Some(AccountServer::Exchange { url, username }) => (
                Kind::Exchange,
                url.clone(),
                username.clone(),
                blank(IMAP_PORT),
                blank(SMTP_PORT),
            ),
            Some(AccountServer::Imap { incoming, outgoing }) => (
                Kind::Imap,
                String::new(),
                String::new(),
                incoming.clone(),
                outgoing.clone(),
            ),
            Some(AccountServer::Google) => (
                Kind::Google,
                String::new(),
                String::new(),
                blank(IMAP_PORT),
                blank(SMTP_PORT),
            ),
            None => (
                Kind::Imap,
                String::new(),
                String::new(),
                blank(IMAP_PORT),
                blank(SMTP_PORT),
            ),
        };
        self.kind = kind;
        self.url.update(cx, |f, cx| f.set_value(url, window, cx));
        self.user.update(cx, |f, cx| f.set_value(user, window, cx));
        for (fields, end) in [(&mut self.incoming, incoming), (&mut self.outgoing, outgoing)] {
            fields.host.update(cx, |f, cx| f.set_value(end.host, window, cx));
            fields
                .port
                .update(cx, |f, cx| f.set_value(end.port.to_string(), window, cx));
            fields.user.update(cx, |f, cx| f.set_value(end.username, window, cx));
            fields.security = end.security;
            fields.oauth = end.oauth;
        }
    }

    /// The server the fields describe; what is missing or wrong, in the window's words.
    fn read(&self, cx: &gpui_kit::App) -> Result<AccountServer, Failure> {
        let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        match self.kind {
            Kind::Google => Ok(AccountServer::Google),
            Kind::Exchange => {
                let url = text(&self.url);
                if url.is_empty() {
                    return Err("Informe o endereço do EWS.".into());
                }
                Ok(AccountServer::Exchange {
                    url,
                    username: text(&self.user),
                })
            }
            Kind::Imap => {
                let end = |fields: &EndpointFields, which: &str| -> Result<Endpoint, Failure> {
                    let host = text(&fields.host);
                    if host.is_empty() {
                        return Err(format!("Informe o nome do servidor de {which}."));
                    }
                    let port = text(&fields.port)
                        .parse::<u16>()
                        .ok()
                        .filter(|p| *p > 0)
                        .ok_or_else(|| format!("A porta do servidor de {which} não é válida."))?;
                    Ok(Endpoint {
                        host,
                        port,
                        security: fields.security,
                        username: text(&fields.user),
                        oauth: fields.oauth,
                    })
                };
                Ok(AccountServer::Imap {
                    incoming: end(&self.incoming, "recebimento")?,
                    outgoing: end(&self.outgoing, "envio")?,
                })
            }
        }
    }
}

/// A configuration as Account Setup lists it: "IMAP — imap.x.com:993 SSL/TLS · SMTP smtp.x.com:465 SSL/TLS".
#[must_use]
pub fn summary(server: &AccountServer) -> String {
    match server {
        AccountServer::Exchange { .. } => "Exchange".into(),
        AccountServer::Google => "Google".into(),
        AccountServer::Imap { incoming, outgoing } => format!(
            "IMAP — {}:{} {} · SMTP {}:{} {}",
            incoming.host,
            incoming.port,
            security(incoming.security),
            outgoing.host,
            outgoing.port,
            security(outgoing.security)
        ),
    }
}

/// Thunderbird's "Segurança da conexão" choices.
const fn security(security: Security) -> &'static str {
    match security {
        Security::Tls => "SSL/TLS",
        Security::StartTls => "STARTTLS",
        Security::Plain => "Nenhuma",
    }
}

/// Whether an address has a name and a domain.
fn valid(address: &str) -> bool {
    address
        .rsplit_once('@')
        .is_some_and(|(user, domain)| !user.is_empty() && !domain.is_empty() && !address.contains(char::is_whitespace))
}

fn input(placeholder: &str, window: &mut Window, cx: &mut Context<SettingsView>) -> Entity<InputState> {
    let placeholder = placeholder.to_owned();
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
}

/// A white card of rows split by hairlines, as Ajustes › Agentes groups its settings.
fn card(rows: Vec<AnyElement>) -> Div {
    let last = rows.len().saturating_sub(1);
    div()
        .flex()
        .flex_col()
        .rounded(px(12.))
        .border_1()
        .border_color(rgba(0x14285014))
        .bg(rgb(0xffffff))
        .children(rows.into_iter().enumerate().map(|(n, row)| {
            div()
                .when(n < last, |d| d.border_b_1().border_color(rgba(0x14285010)))
                .child(row)
        }))
}

/// One row of a [`card`]: its content in a line, the control at the right.
fn card_row() -> Div {
    div().flex().items_center().gap(px(12.)).px(px(16.)).py(px(12.))
}

/// An agent's row in Ajustes › Agentes: its letter on the agent's colour, its name and what PMail has in it; the
/// caller adds the button.
fn agent_line(letter: &'static str, tile: u32, name: &'static str, detail: String) -> Div {
    card_row()
        .child(
            div()
                .size(px(30.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.))
                .bg(rgb(tile))
                .text_color(rgb(0xffffff))
                .font_weight(FontWeight::BOLD)
                .child(letter),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(name)
                .child(div().text_size(px(12.5)).text_color(rgb(look::MUTED)).child(detail)),
        )
}

/// A [`card`] row with a label, a grey line under it and a switch at the right.
fn switch_row(
    id: &'static str,
    label: &'static str,
    detail: &'static str,
    on: bool,
    toggle: impl Fn(&bool, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    card_row()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(label)
                .child(div().text_size(px(12.5)).text_color(rgb(look::MUTED)).child(detail)),
        )
        .child(
            Switch::new(SharedString::from(id))
                .accessibility_label(label)
                .checked(on)
                .on_click(toggle),
        )
        .into_any_element()
}

/// The row of buttons under a form, lined up with its fields.
fn buttons() -> gpui_kit::Div {
    div().flex().items_center().gap(px(8.)).pt(px(10.)).pl(px(224.))
}

/// A value the tests read by its id.
fn text_of(id: &'static str, value: String) -> impl IntoElement {
    div().id(id).test_support().aria_label(value.clone()).child(value)
}

/// What a form says, under its buttons: grey while it waits, green when it went through, red when not.
fn note(id: &'static str, text: String, tone: Tone, indent: f32) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .aria_label(text.clone())
        .pt(px(8.))
        .pl(px(indent))
        .text_size(px(12.5))
        .text_color(rgb(match tone {
            Tone::Wait => look::LABEL,
            Tone::Good => 0x15803d,
            Tone::Bad => 0xb91c1c,
        }))
        .child(text)
}

/// A whole number typed in a field, if it is one above zero.
fn whole(text: &str) -> Option<u32> {
    text.trim().parse().ok().filter(|n| *n > 0)
}

fn section(text: &'static str) -> impl IntoElement {
    div()
        .pt(px(18.))
        .pb(px(8.))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(look::MUTED))
        .child(text)
}

/// The settings' label column: 210 wide, the labels against the field as in Thunderbird's account pages.
const LABELS: look::Labels = look::Labels::End(210.);

/// A labelled row of the settings' forms.
fn line(label: &'static str, control: impl IntoElement) -> Div {
    look::form_row(label, control, LABELS, false).py(px(6.))
}

fn number(input: &Entity<InputState>, id: impl Into<SharedString>) -> impl IntoElement {
    div().w(px(80.)).child(look::field(input, id))
}

fn check(
    id: &'static str,
    label: &'static str,
    on: bool,
    toggle: impl Fn(&bool, &mut Window, &mut gpui_kit::App) + 'static,
) -> impl IntoElement {
    div().py(px(6.)).child(
        Checkbox::new(SharedString::from(id))
            .label(label)
            .checked(on)
            .on_click(toggle),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_above_zero_is_kept() {
        assert_eq!(whole(" 15 "), Some(15));
    }

    #[test]
    fn zero_is_not_an_interval() {
        assert_eq!(whole("0"), None);
    }

    #[test]
    fn an_imap_configuration_reads_as_thunderbird_lists_it() {
        let end = |host: &str, port| Endpoint {
            host: host.into(),
            port,
            security: Security::Tls,
            username: "ana@x.com".into(),
            oauth: false,
        };
        let server = AccountServer::Imap {
            incoming: end("imap.x.com", 993),
            outgoing: end("smtp.x.com", 465),
        };

        assert_eq!(
            summary(&server),
            "IMAP — imap.x.com:993 SSL/TLS · SMTP smtp.x.com:465 SSL/TLS"
        );
    }

    #[test]
    fn an_address_needs_a_name_and_a_domain() {
        assert_eq!(
            [valid("ana@x.com"), valid("@x.com"), valid("ana@"), valid("ana")],
            [true, false, false, false]
        );
    }
}
