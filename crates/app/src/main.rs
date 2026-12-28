//! PMail's desktop app: the window, and beside it the tray icon, the new-mail notifications and starting at login.
//!
//! The process outlives its window: closing it leaves PMail in the tray, syncing, when the settings keep it there and
//! a tray shows the icon. `--background` starts that way, without the window (how the login entry starts it);
//! `--headless` never opens one, nor the tray: a server syncs and answers the commands that way;
//! `--sample` opens the sample mailbox over an empty profile, to try the app without touching the accounts.
//!
//! A first argument that names a command (`pmail buscar fatura`, see [`cli`]) runs it in the profile's PMail, started
//! in the background when none runs, prints its answer and ends: how agents work the mailbox.

// A release build on Windows is a windowed program: no console opens beside it, at login or from a shortcut.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::borrow::Cow;
use std::cell::RefCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::rc::Rc;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

use gpui_kit::component::Theme;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, BorrowAppContext as _, Bounds, Entity, Focusable as _, QuitMode,
    WindowBounds, WindowOptions, px, size,
};
use pmail_app::accounts::Profile;
use pmail_app::desktop::tray::{self, Tray};
use pmail_app::desktop::{APP_ID, Event, autostart};
use pmail_app::instance::{self, Claim, Serving};
use pmail_app::organization::{Organizations, SampleOrganizations};
use pmail_app::prefs::Updates;
use pmail_app::source::{Accounts as _, Draft, Mailbox, Sample};
use pmail_app::update::{self, Ask, Banner, Offer, Stage};
use pmail_app::{MailWindow, Setup, bind_keys, cli, icons, look, newmail};

/// How often the store is looked at for new mail: a counter read, the inbox only queried once it moved.
const WATCH: Duration = Duration::from_secs(2);

/// Runs PMail with no window, tray nor notifications: see [`headless`].
const HEADLESS: &str = "--headless";

/// How long a command waits for the PMail it started to take calls.
const START_WAIT: Duration = Duration::from_secs(30);

/// How much of a command line the agents' history keeps.
const LOGGED_CHARS: usize = 200;

/// The app's state between windows: what opening one needs, the window open now and the tray icon.
struct Shell {
    profile: Arc<Profile>,
    source: Arc<dyn Mailbox>,
    /// The organizations the Administração screen and `pmail admin` reach.
    organizations: Arc<dyn Organizations>,
    /// Whether this is a real profile: the sample one is not watched, kept in the tray nor started at login.
    live: bool,
    window: Window,
    tray: Option<Tray>,
    /// Holds the profile and hears later launches, for as long as the app runs.
    instance: Option<Serving>,
    /// Where the tray, the notifications and later launches send what they ask.
    events: async_channel::Sender<Event>,
    /// This binary, read before an update replaces it (on Linux the running file's path then reads "(deleted)").
    exe: Option<PathBuf>,
    /// Where a newer version stands; the window's banner shows it.
    update: Update,
    /// The binary an installed update replaced, put back if the new one does not start.
    replaced: Option<PathBuf>,
    /// The unread count the tray shows.
    unread: u64,
    /// A draft a command asked to open, waiting for the window.
    draft: Option<Draft>,
}

/// Where a newer version stands.
#[derive(Clone)]
enum Update {
    /// None newer than this binary.
    Current,
    /// Found and left to the person, and whether PMail may put it in place itself.
    Available(Offer, bool),
    Installing(Offer),
    /// In place on disk; this process still runs the previous one until it restarts.
    Ready(Offer),
    /// Handing over to it: the new process is starting.
    Restarting(Offer),
    /// The download, the swap or the restart into it failed, and why; the banner's button tries it again.
    Failed(Offer, String),
}

impl Update {
    /// The banner's words for it.
    fn stage(&self) -> Option<Stage> {
        Some(match self {
            Self::Current => return None,
            Self::Available(offer, installable) => Stage::Available {
                version: offer.version.clone(),
                installable: *installable,
            },
            Self::Installing(offer) => Stage::Installing(offer.version.clone()),
            Self::Ready(offer) | Self::Restarting(offer) => Stage::Ready(offer.version.clone()),
            Self::Failed(_, reason) => Stage::Failed(reason.clone()),
        })
    }
}

/// The mail window, from the app's side.
#[derive(Clone)]
enum Window {
    Closed,
    /// On its way; the message to reveal in it once it opens.
    Opening(Option<i64>),
    Open(AnyWindowHandle, Entity<MailWindow>),
}

type Shared = Rc<RefCell<Shell>>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|first| cli::is_command(first)) {
        return command(&args);
    }
    if args.iter().any(|arg| arg == HEADLESS) {
        return headless();
    }
    let sample = args.iter().any(|arg| arg == "--sample");
    let background = !sample && args.iter().any(|arg| arg == autostart::BACKGROUND);
    // One PMail per profile: a second launch brings the first one's window forward and ends here, before it starts
    // syncing the same store. A background launch (at login) leaves a running one as it is.
    let primary = if sample {
        None
    } else {
        match pmail_store::profile().map(|folder| instance::claim(&folder, !background)) {
            Some(Ok(Claim::Handed)) => return ExitCode::SUCCESS,
            Some(Ok(Claim::First(primary))) => Some(primary),
            Some(Err(error)) => {
                eprintln!("pmail: o perfil não ficou reservado para este processo ({error})");
                None
            }
            None => None,
        }
    };
    // The profile in its folder; one that does not open runs on an empty one in memory, and says why.
    let profile = if sample {
        None
    } else {
        Profile::open()
            .map_err(|error| eprintln!("pmail: o perfil não abriu ({error}); nada será guardado"))
            .ok()
    };
    let live = profile.is_some();
    let profile = match profile {
        Some(profile) => profile,
        None => match pmail_store::Store::in_memory() {
            Ok(store) => Profile::over(Arc::new(store)),
            Err(error) => {
                eprintln!("pmail: nem um perfil em memória abriu ({error})");
                return ExitCode::FAILURE;
            }
        },
    };
    let profile = Arc::new(profile);
    let (source, organizations) = sources(&profile, sample);
    if live {
        start_at_login(&profile);
    }
    let (events, heard) = async_channel::unbounded();
    let shell = Rc::new(RefCell::new(Shell {
        profile,
        source,
        organizations,
        live,
        window: Window::Closed,
        tray: None,
        instance: None,
        events,
        exe: std::env::current_exe().ok(),
        update: Update::Current,
        replaced: None,
        unread: 0,
        draft: None,
    }));
    gpui_kit::application()
        .with_assets(icons::Assets)
        // The window closing ends the app only when nothing else keeps it: see `window_closed`.
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
            style(cx);
            // A PMail restarted into a new version is up: the previous one may end.
            update::report_alive();
            if let Some(primary) = primary {
                serve(&shell, primary);
            }
            cx.on_window_closed({
                let shell = shell.clone();
                move |cx, _| window_closed(&shell, cx)
            })
            .detach();
            // A profile that did not open has no tray to come back by: the window says why even at login.
            if !background || !live {
                show(&shell, None, cx);
            }
            if live {
                start_tray(&shell, cx);
                watch(&shell, cx);
                look_for_updates(&shell, cx);
            }
            let shell = shell.clone();
            cx.spawn(async move |cx| {
                while let Ok(event) = heard.recv().await {
                    cx.update(|cx| match event {
                        Event::Open(message) => show(&shell, message, cx),
                        Event::Compose(draft) => compose(&shell, draft, cx),
                        Event::Quit => quit(&shell, cx),
                    });
                }
            })
            .detach();
        });
    ExitCode::SUCCESS
}

/// What the window reads and administers: the sample's (`--sample`) or the profile's.
fn sources(profile: &Arc<Profile>, sample: bool) -> (Arc<dyn Mailbox>, Arc<dyn Organizations>) {
    if sample {
        (
            Arc::new(Sample::new(chrono::Local::now().date_naive())),
            Arc::new(SampleOrganizations::new()),
        )
    } else {
        (profile.mailbox(), profile.clone())
    }
}

/// Runs the command `args` in the profile's PMail, starting one in the background when none runs, and prints its
/// answer: on stdout when it worked, else on stderr with a failing exit.
fn command(args: &[String]) -> ExitCode {
    // The usage needs no mailbox: no PMail starts for it.
    if args[0] == "ajuda" {
        print!("{}", cli::HELP);
        return ExitCode::SUCCESS;
    }
    let Some(folder) = pmail_store::profile() else {
        eprintln!("erro: não há pasta de perfil (HOME ou APPDATA)");
        return ExitCode::FAILURE;
    };
    let answer = match ask(&folder, args) {
        Ok(answer) => answer,
        Err(error) => {
            eprintln!("erro: {error}");
            return ExitCode::FAILURE;
        }
    };
    if answer.ok {
        println!("{}", answer.text);
        ExitCode::SUCCESS
    } else {
        eprintln!("{}", answer.text);
        ExitCode::FAILURE
    }
}

/// The answer of the profile's PMail to `args`; with none running, one starts in the background and is asked once
/// it takes calls.
fn ask(folder: &Path, args: &[String]) -> Result<instance::Answer, String> {
    if let Some(answer) = instance::request(folder, args).map_err(|error| error.to_string())? {
        return Ok(answer);
    }
    let exe = std::env::current_exe().map_err(|error| format!("o PMail não se achou ({error})"))?;
    let mut start = Command::new(exe);
    start
        .arg(autostart::BACKGROUND)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    detach(&mut start);
    start.spawn().map_err(|error| format!("o PMail não abriu ({error})"))?;
    let until = Instant::now() + START_WAIT;
    loop {
        // The lock comes before the socket: a call in between finds nobody to answer, and tries again.
        if let Ok(Some(answer)) = instance::request(folder, args) {
            return Ok(answer);
        }
        if Instant::now() > until {
            return Err("o PMail aberto em segundo plano não respondeu".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Lets the PMail a command starts outlive the command's terminal.
fn detach(start: &mut Command) {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(start, 0);
    #[cfg(windows)]
    {
        /// `DETACHED_PROCESS`: no console of its own nor the command's.
        const DETACHED: u32 = 0x8;
        std::os::windows::process::CommandExt::creation_flags(start, DETACHED);
    }
}

/// Shows the window with the compose sheet on `draft`, once it is open.
fn compose(shell: &Shared, draft: Draft, cx: &mut App) {
    shell.borrow_mut().draft = Some(draft);
    show(shell, None, cx);
    open_draft(shell, cx);
}

/// Puts the draft a command asked for in the window, when there is one and the window is open.
fn open_draft(shell: &Shared, cx: &mut App) {
    let Window::Open(handle, view) = shell.borrow().window.clone() else {
        return;
    };
    let Some(draft) = shell.borrow_mut().draft.take() else {
        return;
    };
    let _ = handle.update(cx, |_, window, cx| {
        view.update(cx, |view, cx| view.open_draft(draft, window, cx));
    });
}

/// The embedded fonts, and the accent the components draw with.
fn style(cx: &mut App) {
    if let Err(error) = cx
        .text_system()
        .add_fonts(look::FONTS.iter().map(|&font| Cow::Borrowed(font)).collect())
    {
        eprintln!("pmail: the embedded fonts did not load: {error}");
    }
    let theme = Theme::global_mut(cx);
    theme.font_family = look::TEXT.into();
    theme.mono_font_family = look::MONO.into();
    // Checked boxes and radios in the accent blue, as the Exact version drew them.
    let (blue, white): (gpui_kit::Hsla, gpui_kit::Hsla) = (gpui_kit::rgb(look::BLUE).into(), gpui_kit::white());
    theme.primary = blue;
    theme.primary_foreground = white;
    theme.tokens.primary = blue.into();
    theme.tokens.primary_foreground = white.into();
}

/// Brings the window forward, opening it when it is closed, on `message` when there is one.
fn show(shell: &Shared, message: Option<i64>, cx: &mut App) {
    let now = shell.borrow().window.clone();
    match now {
        Window::Open(handle, view) => {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
            if let Some(id) = message {
                view.update(cx, |view, cx| view.reveal(id, cx));
            }
            return;
        }
        Window::Opening(waiting) => {
            shell.borrow_mut().window = Window::Opening(message.or(waiting));
            return;
        }
        Window::Closed => {}
    }
    let (profile, source, organizations) = {
        let mut state = shell.borrow_mut();
        state.window = Window::Opening(message);
        (state.profile.clone(), state.source.clone(), state.organizations.clone())
    };
    let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // The window's class: the desktop entry and the notifications carry the same name.
        app_id: Some(APP_ID.into()),
        ..Default::default()
    };
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        let setup = Setup {
            source,
            accounts: profile.clone(),
            books: profile,
            organizations,
            runner: Arc::new(pmail_app::assistant::Headless),
            files: files_folder(),
            today: chrono::Local::now().date_naive(),
        };
        let view = cx.new(|cx| MailWindow::new(setup, window, cx));
        window.focus(&view.focus_handle(cx), cx);
        view
    });
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| {
            let reveal = match &shell.borrow().window {
                Window::Opening(reveal) => *reveal,
                _ => None,
            };
            match opened {
                Ok((handle, view)) => {
                    shell.borrow_mut().window = Window::Open(handle, view.clone());
                    if let Some(id) = reveal {
                        view.update(cx, |view, cx| view.reveal(id, cx));
                    }
                    open_draft(&shell, cx);
                }
                // No logger is installed: a window that failed to open says so on stderr.
                Err(error) => {
                    eprintln!("pmail: the window did not open: {error}");
                    shell.borrow_mut().window = Window::Closed;
                    window_closed(&shell, cx);
                }
            }
        });
    })
    .detach();
}

/// A window closed: PMail stays in the tray when the settings keep it there and a tray shows the icon, else ends.
fn window_closed(shell: &Shared, cx: &mut App) {
    let windows = cx.windows();
    {
        let mut state = shell.borrow_mut();
        if matches!(&state.window, Window::Open(handle, _) if !windows.contains(handle)) {
            state.window = Window::Closed;
        }
    }
    let state = shell.borrow();
    if !windows.is_empty() || matches!(state.window, Window::Opening(_)) {
        return;
    }
    let stays =
        state.live && state.profile.prefs().desktop.keep_in_tray && state.tray.as_ref().is_some_and(Tray::online);
    let ready = matches!(state.update, Update::Ready(_));
    drop(state);
    if !stays {
        quit(shell, cx);
    } else if ready {
        // In the tray with a new version on disk: nothing on screen to lose, so it takes over now.
        let shell = shell.clone();
        cx.spawn(async move |cx| restart(&shell, cx).await).detach();
    }
}

/// Holds the profile for as long as the app runs; a later launch asks for the window, or runs a command.
fn serve(shell: &Shared, primary: instance::Primary) {
    let (asked, profile, source, organizations) = {
        let state = shell.borrow();
        (
            state.events.clone(),
            state.profile.clone(),
            state.source.clone(),
            state.organizations.clone(),
        )
    };
    let composes = asked.clone();
    shell.borrow_mut().instance = Some(primary.serve(
        move || {
            let _ = asked.send_blocking(Event::Open(None));
        },
        move |args| {
            let (answer, draft) = answer(&args, &profile, &*source, &*organizations);
            if let Some(draft) = draft {
                let _ = composes.send_blocking(Event::Compose(draft));
            }
            answer
        },
    ));
}

/// Runs a command on the profile and keeps it in the agents' history: its answer, and the draft it asks to open.
fn answer(
    args: &[String],
    profile: &Profile,
    source: &dyn Mailbox,
    organizations: &dyn Organizations,
) -> (instance::Answer, Option<Draft>) {
    let reply = cli::run(args, source, organizations, profile.prefs().agents.allowed());
    if let Some((done, count)) = reply.done {
        let line: String = args.join(" ").chars().take(LOGGED_CHARS).collect();
        let count = u32::try_from(count).unwrap_or(u32::MAX);
        if let Err(error) = profile
            .store()
            .log_activity(chrono::Local::now().timestamp(), done.key(), count, &line)
        {
            eprintln!("pmail: the agents' history did not keep a command ({error})");
        }
    }
    let answer = instance::Answer {
        ok: reply.ok,
        text: reply.text,
    };
    (answer, reply.compose)
}

/// Syncs the profile and answers the commands with no window, tray nor notifications, until the process is ended: a
/// server with no screen runs this. Every sync is a transaction of the store, so ending it needs no goodbye.
fn headless() -> ExitCode {
    let Some(folder) = pmail_store::profile() else {
        eprintln!("pmail: não há pasta de perfil (HOME ou APPDATA)");
        return ExitCode::FAILURE;
    };
    let primary = match instance::claim(&folder, false) {
        Ok(Claim::First(primary)) => primary,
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
    let (source, organizations) = sources(&profile, false);
    // Read by each command while it runs and written by the update: a restart waits for a message being sent.
    let running = Arc::new(RwLock::new(()));
    let (commands, reading) = (running.clone(), profile.clone());
    let _serving = primary.serve(
        || eprintln!("pmail: sem janela para mostrar (--headless)"),
        move |args| {
            let _running = commands.read().unwrap_or_else(PoisonError::into_inner);
            headless_answer(&args, &reading, &*source, &*organizations)
        },
    );
    update_headless(&profile, &running)
}

/// A command's answer where there is no window: a draft fails, as there is no compose sheet to open it in and an
/// answer saying it opened would lose the message.
fn headless_answer(
    args: &[String],
    profile: &Profile,
    source: &dyn Mailbox,
    organizations: &dyn Organizations,
) -> instance::Answer {
    match answer(args, profile, source, organizations) {
        (_, Some(_)) => instance::Answer {
            ok: false,
            text: "erro: este PMail roda sem janela e não abre rascunho; use pmail enviar, com o envio por agentes \
                   ligado nos Ajustes"
                .into(),
        },
        (answer, None) => answer,
    }
}

/// Puts each new version in place and restarts into it, when the settings let PMail update itself; a version that does
/// not run here is put back and not tried again. Never returns but to end the process.
fn update_headless(profile: &Profile, running: &RwLock<()>) -> ExitCode {
    let exe = std::env::current_exe().ok().filter(|exe| update::writable(exe));
    let mut refused = String::new();
    loop {
        // First a pause: a release whose binary says another version than its manifest is not a tight loop.
        std::thread::sleep(update::EVERY);
        if let Some(exe) = &exe
            && profile.prefs().updates == Updates::Install
            && let Ok(Some(offer)) = update::check()
            && offer.version != refused
        {
            match place(exe, &offer) {
                Ok(()) => {
                    let _idle = running.write().unwrap_or_else(PoisonError::into_inner);
                    profile.pause();
                    eprintln!("pmail: atualizado para {}", offer.version);
                    let error = relaunch(exe);
                    eprintln!("pmail: a versão nova não abriu ({error})");
                    return ExitCode::FAILURE;
                }
                Err(error) => {
                    eprintln!("pmail: a versão {} não entrou: {error}", offer.version);
                    // A download cut short is tried again; a binary that does not match or run is not.
                    if !matches!(error, update::Error::Network(_)) {
                        refused = offer.version;
                    }
                }
            }
        }
    }
}

/// Downloads `offer` over `exe`, leaving the previous binary there when the new one does not run.
fn place(exe: &Path, offer: &Offer) -> Result<(), update::Error> {
    let old = update::swap(exe, &update::download(offer)?, &offer.sha256, None)?;
    update::try_out(exe).inspect_err(|_| {
        if let Err(error) = update::rollback(exe, &old) {
            eprintln!("pmail: o PMail anterior não voltou ao lugar: {error}");
        }
    })
}

/// Becomes the binary now in `exe`, in this same process: whatever started PMail keeps following it. Returns only
/// when that failed.
#[cfg(unix)]
fn relaunch(exe: &Path) -> std::io::Error {
    std::os::unix::process::CommandExt::exec(Command::new(exe).arg(HEADLESS))
}

/// Ends for whatever started PMail to start it again: Windows has no way to become another program.
#[cfg(windows)]
fn relaunch(_exe: &Path) -> std::io::Error {
    std::io::Error::other("reinicie o PMail")
}

/// Moves the update to `now`, and the window's banner with it.
fn set_update(shell: &Shared, now: Update, cx: &mut App) {
    let stage = now.stage();
    shell.borrow_mut().update = now;
    cx.update_global::<Banner, _>(|banner, _| banner.stage = stage);
}

/// Looks for a new version at start and every few hours, and follows the window's update buttons. With the setting
/// on, a new version installs on its own; otherwise, or when PMail cannot replace its binary, the window offers it.
fn look_for_updates(shell: &Shared, cx: &mut App) {
    let (asks, heard) = async_channel::unbounded();
    cx.set_global(Banner::new(asks.clone()));
    let looking = shell.clone();
    cx.spawn(async move |cx| {
        let mut unreachable = false;
        loop {
            let found = cx.background_spawn(async { update::check() }).await;
            let failed = found.is_err();
            cx.update(|cx| match found {
                Ok(Some(offer)) => offered(&looking, offer, &asks, cx),
                // Once per outage, not once a minute.
                Err(error) if !unreachable => eprintln!("pmail: no update check: {error}"),
                Ok(None) | Err(_) => {}
            });
            unreachable = failed;
            cx.background_executor().timer(update::EVERY).await;
        }
    })
    .detach();
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        while let Ok(ask) = heard.recv().await {
            match ask {
                Ask::Install => install(&shell, cx).await,
                Ask::Restart => restart(&shell, cx).await,
            }
        }
    })
    .detach();
}

/// A newer version was found: installed on its own when the settings say so and PMail may replace its binary,
/// else offered in the window. One being installed or restarted into is left to finish; one already offered, in place
/// or failed gives way only to a newer one, so a look a minute does not download a failing version again and again.
fn offered(shell: &Shared, offer: Offer, asks: &async_channel::Sender<Ask>, cx: &mut App) {
    let state = shell.borrow();
    match &state.update {
        Update::Installing(_) | Update::Restarting(_) => return,
        Update::Available(known, _) | Update::Ready(known) | Update::Failed(known, _)
            if !update::newer(&offer.version, &known.version) =>
        {
            return;
        }
        _ => {}
    }
    let installable = state.exe.as_deref().is_some_and(update::writable);
    let automatic = state.profile.prefs().updates == Updates::Install;
    drop(state);
    set_update(shell, Update::Available(offer, installable), cx);
    if automatic && installable {
        let _ = asks.try_send(Ask::Install);
    }
}

/// Downloads the version offered (or the one that failed) and puts it in place of this binary; with the window
/// closed, restarts into it.
async fn install(shell: &Shared, cx: &mut AsyncApp) {
    let (offer, exe, kept) = {
        let state = shell.borrow();
        let offer = match &state.update {
            Update::Available(offer, true) | Update::Failed(offer, _) => offer.clone(),
            _ => return,
        };
        let Some(exe) = state.exe.clone() else {
            return;
        };
        (offer, exe, state.replaced.clone())
    };
    cx.update(|cx| set_update(shell, Update::Installing(offer.clone()), cx));
    let placed = cx
        .background_spawn({
            let offer = offer.clone();
            async move {
                let bytes = update::download(&offer)?;
                update::swap(&exe, &bytes, &offer.sha256, kept.as_deref())
            }
        })
        .await;
    let closed = cx.update(|cx| match placed {
        Ok(replaced) => {
            shell.borrow_mut().replaced = Some(replaced);
            set_update(shell, Update::Ready(offer), cx);
            matches!(shell.borrow().window, Window::Closed)
        }
        Err(error) => {
            set_update(shell, Update::Failed(offer, error.to_string()), cx);
            false
        }
    });
    if closed {
        restart(shell, cx).await;
    }
}

/// Hands the profile to the new binary: this process stops syncing, lets the profile and the tray go, starts it and
/// waits for its sign of life, then ends. A new binary that does not come up is put back by the previous one, and
/// this process carries on as it was.
async fn restart(shell: &Shared, cx: &mut AsyncApp) {
    let (exe, open, offer) = {
        let state = shell.borrow();
        let (Update::Ready(offer), Some(exe)) = (&state.update, &state.exe) else {
            return;
        };
        (exe.clone(), !matches!(state.window, Window::Closed), offer.clone())
    };
    // Once: closing the window while it waits for the new process asks for a restart again.
    cx.update(|cx| set_update(shell, Update::Restarting(offer.clone()), cx));
    let args: Vec<OsString> = if open {
        Vec::new()
    } else {
        vec![autostart::BACKGROUND.into()]
    };
    cx.update(|_| {
        let mut state = shell.borrow_mut();
        if let Some(serving) = state.instance.take() {
            serving.stop();
        }
        state.profile.pause();
        drop(state.tray.take());
    });
    let started = cx
        .background_spawn({
            let exe = exe.clone();
            async move { update::start_and_wait(&exe, &args) }
        })
        .await;
    cx.update(|cx| {
        let Err(error) = started else {
            quit(shell, cx);
            return;
        };
        let replaced = shell.borrow_mut().replaced.take();
        let restored = replaced.map(|old| update::rollback(&exe, &old));
        let say = match restored {
            Some(Err(back)) => format!("{error}; o PMail anterior não voltou ao lugar: {back}"),
            _ => format!("{error}; o PMail continua na versão anterior"),
        };
        if let Some(Ok(Claim::First(primary))) = pmail_store::profile().map(|folder| instance::claim(&folder, false)) {
            serve(shell, primary);
        }
        shell.borrow().profile.resume();
        start_tray(shell, cx);
        eprintln!("pmail: the new version did not start: {say}");
        set_update(shell, Update::Failed(offer, say), cx);
    });
}

/// Ends PMail, the tray icon first so it does not linger.
fn quit(shell: &Shared, cx: &mut App) {
    drop(shell.borrow_mut().tray.take());
    cx.quit();
}

/// Puts the icon in the tray, off the window's thread. Started in the background with no tray to come back by,
/// PMail opens its window instead of running unseen.
fn start_tray(shell: &Shared, cx: &mut App) {
    let events = shell.borrow().events.clone();
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        let started = cx.background_spawn(async move { tray::start(events) }).await;
        cx.update(|cx| match started {
            Ok(tray) => {
                tray.set_unread(shell.borrow().unread);
                shell.borrow_mut().tray = Some(tray);
            }
            Err(error) => {
                eprintln!("pmail: no tray icon: {error}");
                let unseen = matches!(shell.borrow().window, Window::Closed);
                if unseen {
                    show(&shell, None, cx);
                }
            }
        });
    })
    .detach();
}

/// Follows the store for as long as the app runs: the tray's unread count, and a notification for each message a
/// sync brings into an inbox while the window is not in front.
fn watch(shell: &Shared, cx: &mut App) {
    let profile = shell.borrow().profile.clone();
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        let mut seen = None;
        loop {
            // First a pause: the tray comes up meanwhile, to show what the first look finds.
            cx.background_executor().timer(WATCH).await;
            let version = profile.store().version();
            if seen == Some(version) {
                continue;
            }
            seen = Some(version);
            // New mail waits in the store for a tray to announce it.
            let announcing = cx.update(|_| shell.borrow().tray.is_some());
            let reading = profile.clone();
            let (unread, arrived) = cx
                .background_spawn(async move {
                    let store = reading.store();
                    let arrived = if announcing {
                        store.take_arrived().unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    (store.inbox_unread().ok(), arrived)
                })
                .await;
            cx.update(|cx| tell_desktop(&shell, unread, &arrived, cx));
        }
    })
    .detach();
}

/// Puts a changed unread count on the tray icon and announces `arrived` mail unless the window is in front.
fn tell_desktop(shell: &Shared, unread: Option<u64>, arrived: &[pmail_store::MessageRow], cx: &mut App) {
    let mut state = shell.borrow_mut();
    let changed = unread.filter(|&n| n != state.unread);
    if let Some(n) = changed {
        state.unread = n;
    }
    let Some(tray) = &state.tray else {
        return;
    };
    if let Some(n) = changed {
        tray.set_unread(n);
    }
    let in_front = match &state.window {
        Window::Open(handle, _) => handle
            .update(cx, |_, window, _| window.is_window_active())
            .unwrap_or(false),
        _ => false,
    };
    if !in_front {
        for notice in newmail::notices(arrived) {
            tray.notify(&notice);
        }
    }
}

/// Writes or removes the login entry as the settings say, for the binary running now. The separate tray program's
/// entry, from before it joined the app, is taken away, and starting at login stays on for whoever had it.
fn start_at_login(profile: &Profile) {
    let mut prefs = profile.prefs();
    if autostart::take_legacy().unwrap_or(false) && !prefs.desktop.start_at_login {
        prefs.desktop.start_at_login = true;
        if let Err(error) = profile.save_prefs(&prefs) {
            eprintln!("pmail: the settings were not saved: {error}");
        }
    }
    profile.follow_login(prefs.desktop.start_at_login);
}

/// Where an opened attachment is written: the session's own runtime folder, which only this user reads and the system
/// empties at logout, else the temporary folder.
fn files_folder() -> std::path::PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map_or_else(std::env::temp_dir, std::path::PathBuf::from)
        .join("pmail")
}
