//! The window over the sample mailbox, on a fixed day, for the UI tests: each test opens its own and drives it as a
//! person would, by clicks, keys and typing, then checks the mailbox itself.

#![allow(dead_code, reason = "each test binary uses part of the harness")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use chrono::NaiveDateTime;
use futures::channel::oneshot;
use gpui_kit::test::{ElementSnapshot, TestWindowExt as _};
use gpui_kit::{
    App, AppContext as _, Entity, Focusable as _, TestAppContext, Window, WindowHandle, base::Root, px, size,
};
use pmail_app::accounts::Profile;
use pmail_app::agents::Seen;
use pmail_app::assistant::{Ask, Runner, Said};
use pmail_app::organization::SampleOrganizations;
use pmail_app::prefs::{Agent, Prefs};
use pmail_app::source::{
    Account, AccountServer, Accounts, Act, Activity as AgentActivity, Draft, Event, Failure, Filter, Folder,
    GoogleSignIn, Identity, Listing, Mailbox, NewAccount, NewEvent, NewFilter, Place, Sample, Status,
};
use pmail_app::wire::{Loopback, Remote, Served};
use pmail_app::{MailWindow, Setup};
use pmail_core::Message;

/// A Sunday: the sample's events fall around it.
pub fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 13).expect("a real day")
}

/// The password the fake accounts' servers take.
pub const PASSWORD: &str = "certa";

/// The Google sign-in page the fake opens for an address.
pub fn google_url(address: &str) -> String {
    format!("https://accounts.google.com/o/oauth2/v2/auth?login_hint={address}")
}

type Done = oneshot::Sender<Result<i64, Failure>>;

/// What a Google sign-in started with: the name, full name, address and account.
pub type Begun = (String, String, String, Option<i64>);

/// The profile's accounts in memory: a server signs in only with [`PASSWORD`]; the autodetection answers what the
/// test put in `found`; a Google sign-in waits until the test ends it.
#[derive(Default)]
pub struct FakeAccounts {
    pub accounts: Mutex<Vec<Account>>,
    pub prefs: Mutex<Prefs>,
    /// What [`Accounts::detect`] answers.
    pub found: Mutex<Option<Result<Vec<AccountServer>, Failure>>>,
    /// The password each account was added or updated with.
    pub passwords: Mutex<Vec<(i64, String)>>,
    /// The name, full name, address and account the last Google sign-in started with.
    pub begun: Mutex<Option<Begun>>,
    /// Ends the Google sign-in under way.
    pub waiting: Arc<Mutex<Option<Done>>>,
    pub synced: Mutex<Vec<i64>>,
    /// Why each account's last sync failed, for [`Accounts::status`].
    pub failed: Mutex<Vec<(i64, String)>>,
    /// What [`Accounts::agents`] answers; installing and removing change it.
    pub agents: Mutex<Vec<Seen>>,
    /// What [`Accounts::activity`] answers.
    pub activity: Mutex<AgentActivity>,
}

impl FakeAccounts {
    fn next_id(&self) -> i64 {
        self.accounts
            .lock()
            .expect("the lock")
            .iter()
            .map(|a| a.id)
            .max()
            .unwrap_or(0)
            + 1
    }

    /// Keeps an account as the store would, with Thunderbird's defaults; its id.
    pub fn keep(&self, new: &NewAccount) -> i64 {
        let id = self.next_id();
        let mut accounts = self.accounts.lock().expect("the lock");
        let position = i64::try_from(accounts.len()).expect("few accounts");
        accounts.push(Account {
            id,
            name: new.name.clone(),
            position,
            server: new.server.clone(),
            full_name: new.full_name.clone(),
            email: new.email.clone(),
            reply_to: String::new(),
            organization: String::new(),
            signature: String::new(),
            sign_replies: true,
            sign_forwards: false,
            check_new: true,
            check_minutes: 10,
            delete_now: false,
        });
        id
    }
}

impl Accounts for FakeAccounts {
    fn list(&self) -> Vec<Account> {
        self.accounts.lock().expect("the lock").clone()
    }

    fn status(&self, id: i64) -> Status {
        let error = self
            .failed
            .lock()
            .expect("the lock")
            .iter()
            .find(|(failed, _)| *failed == id)
            .map(|(_, error)| error.clone());
        Status { error }
    }

    fn detect(&self, _: &str, _: &str) -> Result<Vec<AccountServer>, Failure> {
        self.found
            .lock()
            .expect("the lock")
            .clone()
            .unwrap_or_else(|| Err("nenhum servidor de e-mail encontrado".to_owned()))
    }

    fn add(&self, new: &NewAccount, password: &str) -> Result<i64, Failure> {
        if password != PASSWORD {
            return Err("o servidor recusou o usuário ou a senha".to_owned());
        }
        let id = self.keep(new);
        self.passwords.lock().expect("the lock").push((id, password.to_owned()));
        Ok(id)
    }

    fn update(&self, account: &Account, password: Option<&str>) -> Result<(), Failure> {
        if let Some(password) = password.filter(|p| !p.is_empty()) {
            if password != PASSWORD {
                return Err("o servidor recusou o usuário ou a senha".to_owned());
            }
            self.passwords
                .lock()
                .expect("the lock")
                .push((account.id, password.to_owned()));
        }
        let mut accounts = self.accounts.lock().expect("the lock");
        let kept = accounts
            .iter_mut()
            .find(|a| a.id == account.id)
            .ok_or_else(|| "conta inexistente".to_owned())?;
        *kept = account.clone();
        Ok(())
    }

    fn remove(&self, id: i64) -> Result<(), Failure> {
        self.accounts.lock().expect("the lock").retain(|a| a.id != id);
        Ok(())
    }

    fn order(&self, ids: &[i64]) -> Result<(), Failure> {
        let mut accounts = self.accounts.lock().expect("the lock");
        accounts.sort_by_key(|a| ids.iter().position(|id| *id == a.id).unwrap_or(usize::MAX));
        Ok(())
    }

    fn sync_now(&self, id: i64) {
        self.synced.lock().expect("the lock").push(id);
    }

    fn google_begin(
        &self,
        name: &str,
        full_name: &str,
        address: &str,
        account: Option<i64>,
    ) -> Result<GoogleSignIn, Failure> {
        *self.begun.lock().expect("the lock") =
            Some((name.to_owned(), full_name.to_owned(), address.to_owned(), account));
        let (done, wait) = oneshot::channel();
        *self.waiting.lock().expect("the lock") = Some(done);
        let waiting = self.waiting.clone();
        Ok(GoogleSignIn {
            url: google_url(address),
            done: Box::pin(async move { wait.await.unwrap_or_else(|_| Err("a espera acabou".to_owned())) }),
            cancel: Box::new(move || {
                if let Some(done) = waiting.lock().expect("the lock").take() {
                    let _ = done.send(Err("o login com o Google foi cancelado".to_owned()));
                }
            }),
        })
    }

    fn prefs(&self) -> Prefs {
        self.prefs.lock().expect("the lock").clone()
    }

    fn save_prefs(&self, prefs: &Prefs) -> Result<(), Failure> {
        *self.prefs.lock().expect("the lock") = prefs.clone();
        Ok(())
    }

    fn agents(&self) -> Vec<Seen> {
        self.agents.lock().expect("the lock").clone()
    }

    fn set_agent(&self, agent: Agent, install: bool) -> Result<(), Failure> {
        let mut agents = self.agents.lock().expect("the lock");
        let seen = agents
            .iter_mut()
            .find(|seen| seen.agent == agent && seen.found)
            .ok_or("o agente não está nesta máquina")?;
        seen.plugin = install.then(|| "0.1.0".to_owned());
        Ok(())
    }

    fn activity(&self, limit: u32) -> AgentActivity {
        let (totals, mut last) = self.activity.lock().expect("the lock").clone();
        last.truncate(limit as usize);
        (totals, last)
    }
}

/// An agent that says what the test scripted, and keeps what it was asked. It stays on the line after its script,
/// as a real agent does until it ends.
#[derive(Default)]
pub struct ScriptedAgent {
    pub script: Mutex<Vec<Said>>,
    pub asked: Mutex<Vec<(Agent, Ask)>>,
    lines: Mutex<Vec<async_channel::Sender<Said>>>,
}

impl Runner for ScriptedAgent {
    fn run(&self, agent: Agent, ask: Ask, said: async_channel::Sender<Said>) {
        self.asked.lock().expect("the lock").push((agent, ask));
        for what in self.script.lock().expect("the lock").iter().cloned() {
            said.send_blocking(what).expect("the window listens");
        }
        self.lines.lock().expect("the lock").push(said);
    }
}

impl ScriptedAgent {
    /// What the agent will say to each question from now on.
    pub fn will_say(&self, script: Vec<Said>) {
        *self.script.lock().expect("the lock") = script;
    }

    pub fn asked(&self) -> Vec<(Agent, Ask)> {
        self.asked.lock().expect("the lock").clone()
    }
}

pub struct Harness {
    handle: WindowHandle<Root>,
    pub view: Entity<MailWindow>,
    pub mailbox: Arc<Sample>,
    pub accounts: Arc<FakeAccounts>,
    pub agent: Arc<ScriptedAgent>,
    /// The organizations the Administração screen reaches: none administered unless the test opened them.
    pub organizations: Arc<SampleOrganizations>,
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
    open_full(cx, mailbox.clone(), mailbox, prefs, None, SampleOrganizations::none())
}

/// The window over the sample with the sample's organization administered through the account "Trabalho" (id 1).
pub fn open_administered(cx: &mut TestAppContext) -> Harness {
    let mailbox = Arc::new(Sample::new(today()));
    open_full(cx, mailbox.clone(), mailbox, quick(), None, SampleOrganizations::new())
}

/// The window over `source`, which may wrap `mailbox` to change how some calls answer.
pub fn open_over(cx: &mut TestAppContext, source: Arc<dyn Mailbox>, mailbox: Arc<Sample>) -> Harness {
    open_full(cx, source, mailbox, quick(), None, SampleOrganizations::none())
}

/// The sample, noting which of the calls that read the store's accounts (`accounts`, `identities`) came while the
/// window's own code ran on the UI thread, rather than from a task it started.
pub struct Watched {
    pub sample: Arc<Sample>,
    /// Set while the test runs the window's code, before its tasks run.
    on_ui: AtomicBool,
    seen: Mutex<Vec<&'static str>>,
}

impl Watched {
    fn note(&self, call: &'static str) {
        if self.on_ui.load(Ordering::Acquire) {
            self.seen.lock().expect("the lock").push(call);
        }
    }

    /// The calls made on the UI thread so far.
    pub fn on_ui(&self) -> Vec<&'static str> {
        self.seen.lock().expect("the lock").clone()
    }
}

impl Mailbox for Watched {
    fn accounts(&self) -> Vec<String> {
        self.note("accounts");
        self.sample.accounts()
    }
    fn live(&self) -> bool {
        self.sample.live()
    }
    fn folders(&self) -> Result<Vec<Folder>, Failure> {
        self.sample.folders()
    }
    fn list(&self, place: &Place, limit: u32) -> Result<Listing, Failure> {
        self.sample.list(place, limit)
    }
    fn body(&self, id: &str) -> Result<String, Failure> {
        self.sample.body(id)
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
    fn identities(&self) -> Vec<Identity> {
        self.note("identities");
        self.sample.identities()
    }
}

/// The window over the sample with `identities`, watched for reads of the accounts on the UI thread.
pub fn open_watched(cx: &mut TestAppContext, identities: Vec<Identity>) -> (Harness, Arc<Watched>) {
    let sample = Arc::new(Sample::new(today()));
    sample.set_identities(identities);
    let watched = Arc::new(Watched {
        sample: sample.clone(),
        on_ui: AtomicBool::new(false),
        seen: Mutex::new(Vec::new()),
    });
    let app = open_full(
        cx,
        watched.clone(),
        sample,
        quick(),
        Some(&watched.on_ui),
        SampleOrganizations::none(),
    );
    (app, watched)
}

/// `ui`, when given, is set while the window is built, before the tasks it starts run.
fn open_full(
    cx: &mut TestAppContext,
    source: Arc<dyn Mailbox>,
    mailbox: Arc<Sample>,
    prefs: Prefs,
    ui: Option<&AtomicBool>,
    organizations: SampleOrganizations,
) -> Harness {
    let organizations = Arc::new(organizations);
    cx.update(|cx| {
        gpui_kit::init(cx);
        pmail_app::bind_keys(cx);
    });
    let accounts = Arc::new(FakeAccounts {
        prefs: Mutex::new(prefs),
        ..FakeAccounts::default()
    });
    let books = Arc::new(Profile::over(Arc::new(
        pmail_store::Store::in_memory().expect("an in-memory profile"),
    )));
    let agent = Arc::new(ScriptedAgent::default());
    // Everything the screens read and change crosses as it does to the service. The accounts stay on this side: a
    // Google sign-in is waited for in the service, and here that wait would hold the test's one thread.
    let service = Arc::new(Remote::new(Arc::new(Loopback(Served::new(
        source,
        accounts.clone(),
        books,
        organizations.clone(),
    )))));
    let setup = Setup {
        source: service.clone(),
        accounts: accounts.clone(),
        books: service.clone(),
        runner: agent.clone(),
        organizations: service,
        // Each test runs in a process of its own, so its files do not meet another test's.
        files: std::env::temp_dir().join(format!("pmail-test-{}", std::process::id())),
        today: today(),
    };
    let mut view = None;
    ui.inspect(|ui| ui.store(true, Ordering::Release));
    let handle = cx.open_window(size(px(1344.), px(820.)), |window, cx| {
        let mail = cx.new(|cx| MailWindow::new(setup, window, cx));
        window.focus(&mail.focus_handle(cx), cx);
        view = Some(mail.clone());
        Root::new(mail, window, cx)
    });
    ui.inspect(|ui| ui.store(false, Ordering::Release));
    cx.run_until_parked();
    Harness {
        handle,
        view: view.expect("the window built its view"),
        mailbox,
        accounts,
        agent,
        organizations,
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

    /// As [`Harness::act`], with `watched` told the UI thread is busy while `act` runs, before its tasks do.
    pub fn act_watched<R>(
        &self,
        cx: &mut TestAppContext,
        watched: &Watched,
        act: impl FnOnce(&mut Window, &mut App) -> R,
    ) -> R {
        self.act(cx, |window, cx| {
            watched.on_ui.store(true, Ordering::Release);
            let out = act(window, cx);
            watched.on_ui.store(false, Ordering::Release);
            out
        })
    }

    pub fn click(&self, cx: &mut TestAppContext, id: &str) {
        let id = id.to_owned();
        self.act(cx, |window, cx| window.click(id, cx));
    }

    #[allow(dead_code, reason = "not every test file selects words")]
    pub fn double_click(&self, cx: &mut TestAppContext, id: &str) {
        let id = id.to_owned();
        self.act(cx, |window, cx| window.double_click(id, cx));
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

    /// Google answers the sign-in under way: the account `address` is kept.
    pub fn finish_google(&self, cx: &mut TestAppContext, address: &str) {
        let id = self.accounts.keep(&NewAccount {
            name: address.to_owned(),
            full_name: String::new(),
            email: address.to_owned(),
            server: AccountServer::Google,
        });
        let done = self.accounts.waiting.lock().expect("the lock").take();
        let _ = done.expect("a sign-in under way").send(Ok(id));
        cx.run_until_parked();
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
