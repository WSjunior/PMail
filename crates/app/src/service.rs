//! The service: the process that has the profile. It syncs, sends, answers the windows' calls and the `pmail`
//! commands, shows the tray icon and the notifications, and puts each new version of itself in place, all with no
//! window and none of GPUI. A window is another process ([`crate::shell`]) that comes and goes over a
//! [`crate::link`].
//!
//! [`Kind::Desktop`] is `pmail --background`, one per person's session; [`Kind::Headless`] is `pmail --headless`, for
//! a machine with no screen: the same without tray, notifications nor windows of its own.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Duration;

use serde::Deserialize;

use crate::accounts::Profile;
use crate::alerts::{self, Alerts, Watch, consent};
use crate::desktop::session::{self, Session};
use crate::desktop::tray::{self, Tray};
use crate::desktop::{Event, autostart};
use crate::instance::{self, Answer, Answers, Claim, Serving};
use crate::link::{self, Hello, News, Welcome, same_file};
use crate::source::{Accounts as _, Draft};
use crate::update::{self, Stage};
use crate::wire::{PROTOCOL, Served};
use crate::{cli, newmail};

mod updates;
mod windows;

use updates::Job;
use windows::Windows;

/// How often the store is looked at for new mail: a counter read, the inbox only queried once it moved.
const WATCH: Duration = Duration::from_secs(2);

/// How long until the tray is tried again when the session has none yet.
const TRAY_AGAIN: Duration = Duration::from_secs(30);

/// How much of a command line the agents' history keeps.
const LOGGED_CHARS: usize = 200;

/// Where the service runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// In a person's session, with the tray icon and the notifications, opening the window when asked.
    Desktop,
    /// On a machine with no screen.
    Headless,
}

struct Service {
    kind: Kind,
    folder: PathBuf,
    /// This binary, read before an update replaces it (on Linux the running file's path then reads "(deleted)").
    exe: Option<PathBuf>,
    profile: Arc<Profile>,
    served: Served,
    windows: Windows,
    /// Where the windows open.
    session: Mutex<Session>,
    /// Whether the compositor of a session is followed, to end with it.
    following: AtomicBool,
    /// Where a newer version stands, for the windows' banner.
    stage: Mutex<Option<Stage>>,
    tray: Mutex<Option<Tray>>,
    /// The unread count the tray shows.
    unread: AtomicU64,
    /// What the tray, the notifications and the requests ask.
    events: async_channel::Sender<Event>,
    /// The Google sign-in a command started.
    sign_in: cli::SignIn,
    alerts: Alerts,
    /// Held while an alert is being delivered, and by an update, which would cut the delivery short.
    alerting: Mutex<()>,
    /// What the updates are asked.
    jobs: mpsc::Sender<Job>,
    /// Holds the profile and hears the requests, for as long as the service runs.
    serving: Mutex<Option<Serving>>,
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs the service until it is asked to end, its session does, or a new version takes its place.
pub fn run(kind: Kind) -> ExitCode {
    let Some(folder) = pmail_store::profile() else {
        eprintln!("pmail: não há pasta de perfil (HOME ou APPDATA)");
        return ExitCode::FAILURE;
    };
    let primary = match instance::claim(&folder) {
        Ok(Claim::First(primary)) => primary,
        Ok(Claim::Handed) if kind == Kind::Desktop => {
            // A login found the service running: it may have been started outside the desktop, and learns of it.
            if let Ok(here) = serde_json::to_string(&Session::here()) {
                let _ = instance::session(&folder, &here);
            }
            return ExitCode::SUCCESS;
        }
        Ok(Claim::Handed) => {
            eprintln!("pmail: já há um PMail aberto neste perfil");
            return ExitCode::FAILURE;
        }
        Err(error) => {
            eprintln!("pmail: o perfil não ficou reservado para este processo ({error})");
            return ExitCode::FAILURE;
        }
    };
    let profile = match Profile::open() {
        Ok(profile) => Arc::new(profile),
        Err(error) => {
            eprintln!("pmail: o perfil não abriu ({error})");
            return ExitCode::FAILURE;
        }
    };
    let (events, heard) = async_channel::unbounded();
    let (jobs, asked) = mpsc::channel();
    let service = Arc::new(Service {
        kind,
        folder,
        exe: std::env::current_exe().ok(),
        served: Served::new(profile.mailbox(), profile.clone(), profile.clone(), profile.clone()),
        alerts: profile.alerts(),
        alerting: Mutex::new(()),
        profile,
        windows: Windows::default(),
        session: Mutex::new(Session::here()),
        following: AtomicBool::new(false),
        stage: Mutex::new(None),
        tray: Mutex::new(None),
        unread: AtomicU64::new(0),
        events,
        sign_in: cli::SignIn::default(),
        jobs,
        serving: Mutex::new(None),
    });
    *lock(&service.serving) = Some(primary.serve(service.clone()));
    // A service started by the previous version is up: that one may end.
    update::report_alive();
    service.thread("pmail-updates", move |service| updates::run(service, &asked));
    service.thread("pmail-alerts", Service::alert);
    if kind == Kind::Desktop {
        service.start_at_login();
        service.follow_session();
        service.start_tray();
        service.thread("pmail-watch", Service::watch);
    }
    while let Ok(event) = heard.recv_blocking() {
        match event {
            Event::Open(message) => service.open(News::Open(message)),
            Event::Compose(draft) => service.open(News::Compose(draft)),
            Event::Quit => break,
        }
    }
    service.windows.tell(&News::Quit);
    // The icon first, so it does not linger.
    drop(lock(&service.tray).take());
    ExitCode::SUCCESS
}

/// What a window's call asks of the service itself.
#[derive(Deserialize)]
#[serde(tag = "method", content = "args")]
enum Word {
    /// The window lets the service go; `true` when the person closed it.
    #[serde(rename = "window.leave")]
    Leave(u64, bool),
    #[serde(rename = "window.front")]
    Front(u64, bool),
    /// The banner's "Instalar".
    #[serde(rename = "window.install")]
    Install(()),
}

impl Answers for Service {
    fn show(&self) {
        if self.kind == Kind::Headless {
            eprintln!("pmail: sem janela para mostrar (--headless)");
            return;
        }
        let _ = self.events.send_blocking(Event::Open(None));
    }

    fn run(&self, args: Vec<String>) -> Answer {
        let (answer, draft) = self.command(&args);
        match draft {
            Some(draft) if self.kind == Kind::Desktop => {
                let _ = self.events.send_blocking(Event::Compose(draft));
                answer
            }
            // An answer saying it opened would lose the message.
            Some(_) => Answer {
                ok: false,
                text: "erro: este PMail roda sem janela e não abre rascunho; use pmail enviar, com o envio por \
                       agentes ligado nos Ajustes"
                    .into(),
                later: false,
            },
            None => answer,
        }
    }

    fn call(&self, call: &str) -> String {
        match serde_json::from_str(call) {
            Ok(word) => {
                self.word(&word);
                "=null".into()
            }
            Err(_) => self.served.answer(call),
        }
    }

    fn window(&self, hello: &str, line: &mut dyn Write) {
        let hello: Hello = serde_json::from_str(hello).unwrap_or_default();
        let renew = hello.first
            && update::newer(&hello.version, update::CURRENT)
            && self.exe.as_ref().is_some_and(|exe| same_file(exe, &hello.exe));
        self.enter_session(hello.session);
        // One window: the person's second launch brings the open one forward.
        let taken = hello.first && self.windows.tell(&News::Open(None));
        let joined = (!taken).then(|| self.windows.join(hello.front));
        let welcome = Welcome {
            taken,
            id: joined.as_ref().map_or(0, |line| line.id),
            version: update::CURRENT.into(),
            protocol: PROTOCOL,
            exe: self.exe.clone().unwrap_or_default(),
            stage: lock(&self.stage).clone(),
        };
        let said = serde_json::to_string(&welcome)
            .is_ok_and(|welcome| writeln!(line, "{welcome}").and_then(|()| line.flush()).is_ok());
        let Some(joined) = joined else {
            return;
        };
        if said {
            if renew {
                // The binary on disk is already a later one, put there by hand: the service steps into it.
                let _ = self.jobs.send(Job::Renew);
            }
            joined.write(line);
        }
        if self.windows.leave(joined.id) {
            // Nobody is left to come back to the browser's sign-in for.
            self.served.cancel_sign_ins();
        }
    }

    fn session(&self, session: &str) {
        if let Ok(session) = serde_json::from_str(session) {
            self.enter_session(session);
        }
    }
}

impl Service {
    /// Runs `work` on a thread of its own, for as long as the process.
    fn thread(self: &Arc<Self>, name: &str, work: impl FnOnce(&Arc<Self>) + Send + 'static) {
        let service = self.clone();
        if let Err(error) = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || work(&service))
        {
            eprintln!("pmail: no thread for {name} ({error})");
        }
    }

    fn word(&self, word: &Word) {
        match *word {
            Word::Front(id, front) => self.windows.set_front(id, front),
            Word::Install(()) => {
                let _ = self.jobs.send(Job::Install);
            }
            Word::Leave(id, closed) => {
                let last = self.windows.leave(id);
                if closed && last && self.kind == Kind::Desktop && !self.profile.prefs().desktop.keep_in_tray {
                    let _ = self.events.send_blocking(Event::Quit);
                }
            }
        }
    }

    /// Runs a command on the profile and keeps it in the agents' history: its answer, and the draft it asks to open.
    fn command(&self, args: &[String]) -> (Answer, Option<Draft>) {
        let allowed = self.profile.prefs().agents.allowed();
        let reply = if args.first().is_some_and(|first| first == cli::SIGN_IN) {
            self.sign_in.run(&args[1..], &*self.profile)
        } else if cli::alerts::changes(args) && !consent::taken(&self.folder, args) {
            cli::alerts::unproved()
        } else if cli::alerts::takes(args) {
            cli::alerts::run(args, &self.alerts, chrono::Local::now().timestamp())
        } else {
            cli::run(args, &*self.served.mailbox, &*self.served.organizations, allowed)
        };
        if let Some((done, count)) = reply.done {
            let line: String = args.join(" ").chars().take(LOGGED_CHARS).collect();
            let count = u32::try_from(count).unwrap_or(u32::MAX);
            if let Err(error) =
                self.profile
                    .store()
                    .log_activity(chrono::Local::now().timestamp(), done.key(), count, &line)
            {
                eprintln!("pmail: the agents' history did not keep a command ({error})");
            }
        }
        let answer = Answer {
            ok: reply.ok,
            text: reply.text,
            later: false,
        };
        (answer, reply.compose)
    }

    /// Brings the window forward with `news`, starting one when none is open.
    fn open(self: &Arc<Self>, news: News) {
        crate::desktop::yield_front();
        if self.windows.tell(&news) || !self.windows.await_next(news) {
            return;
        }
        let Some(exe) = &self.exe else {
            return;
        };
        let mut start = Command::new(exe);
        lock(&self.session).place(&mut start);
        link::detach(&mut start);
        // The sign of life was this service's to give.
        start.env_remove(update::ALIVE_ENV);
        match start.spawn() {
            // Waited for, so a window that ends leaves no process behind, and one that did not open is known.
            Ok(mut window) => self.thread("pmail-window", move |service| {
                let _ = window.wait();
                service.windows.failed();
            }),
            Err(error) => {
                eprintln!("pmail: the window did not open: {error}");
                self.windows.failed();
            }
        }
    }

    /// Takes a session a window or a login is in as the one to work in: the last one is where the person is.
    fn enter_session(&self, session: Session) {
        if session.display().is_none() {
            return;
        }
        *lock(&self.session) = session;
        self.follow_session();
    }

    /// Ends with the desktop session, once there is one.
    fn follow_session(&self) {
        if self.kind == Kind::Headless {
            return;
        }
        let Some(display) = lock(&self.session).display().map(str::to_owned) else {
            return;
        };
        if !self.following.swap(true, Ordering::AcqRel) {
            let events = self.events.clone();
            session::watch(&display, move || {
                let _ = events.send_blocking(Event::Quit);
            });
        }
    }

    /// Writes or removes the login entry as the settings say, for the binary running now. The separate tray program's
    /// entry, from before it joined the app, is taken away, and starting at login stays on for whoever had it.
    fn start_at_login(&self) {
        let mut prefs = self.profile.prefs();
        if autostart::take_legacy().unwrap_or(false) && !prefs.desktop.start_at_login {
            prefs.desktop.start_at_login = true;
            if let Err(error) = self.profile.save_prefs(&prefs) {
                eprintln!("pmail: the settings were not saved: {error}");
            }
        }
        self.profile.follow_login(prefs.desktop.start_at_login);
    }

    /// Puts the icon in the tray, trying again for as long as there is none to put it in: the service may be up before
    /// the desktop is.
    fn start_tray(self: &Arc<Self>) {
        self.thread("pmail-tray-start", |service| {
            let mut told = false;
            // With the profile let go, this process is ending: the next service brings its own icon.
            while lock(&service.serving).is_some() {
                match tray::start(service.events.clone()) {
                    Ok(tray) => {
                        tray.set_unread(service.unread.load(Ordering::Relaxed));
                        *lock(&service.tray) = Some(tray);
                        return;
                    }
                    Err(error) if !told => {
                        told = true;
                        eprintln!("pmail: no tray icon: {error}");
                    }
                    Err(_) => {}
                }
                std::thread::sleep(TRAY_AGAIN);
            }
        });
    }

    /// Checks the mail each sync brings against the person's alerts, and delivers them, with or without a window or a
    /// tray.
    fn alert(self: &Arc<Self>) {
        let mut watch = Watch::default();
        let mut seen = None;
        let mut next = None;
        if let Err(error) = self.alerts.start() {
            eprintln!("pmail: the alerts did not start: {error}");
        }
        loop {
            std::thread::sleep(WATCH);
            let version = self.profile.store().version();
            let clock = || chrono::Local::now().timestamp();
            if seen == Some(version) && next.is_none_or(|next| next > clock()) {
                continue;
            }
            let _delivering = lock(&self.alerting);
            // With the profile let go, the alerts are the next service's.
            if lock(&self.serving).is_none() {
                continue;
            }
            seen = Some(version);
            next = watch.pass(&self.alerts, &alerts::Programs, &clock);
        }
    }

    /// Follows the store: the tray's unread count, and a notification for each message a sync brings into an inbox
    /// while no window is in front.
    fn watch(self: &Arc<Self>) {
        let mut seen = None;
        loop {
            // First a pause: the tray comes up meanwhile, to show what the first look finds.
            std::thread::sleep(WATCH);
            let store = self.profile.store();
            let version = store.version();
            // New mail waits in the store for a tray to announce it.
            let tray = lock(&self.tray);
            let Some(tray) = tray.as_ref() else {
                continue;
            };
            if seen.replace(version) == Some(version) {
                continue;
            }
            if let Ok(unread) = store.inbox_unread()
                && self.unread.swap(unread, Ordering::Relaxed) != unread
            {
                tray.set_unread(unread);
            }
            let arrived = store.take_arrived().unwrap_or_default();
            if !self.windows.front() {
                for notice in newmail::notices(&arrived) {
                    tray.notify(&notice);
                }
            }
        }
    }

    /// Moves the update to `now`, and the windows' banner with it.
    fn set_stage(&self, now: Option<Stage>) {
        lock(&self.stage).clone_from(&now);
        self.windows.tell_all(&News::Stage(now));
    }
}
