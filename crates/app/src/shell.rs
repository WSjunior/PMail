//! The window's process: the mail window over the profile's service, or over the sample mailbox (`--sample`). Closing
//! it ends this process and leaves the service as it is; a service that restarts into a new version leaves the window
//! as it is, but for the banner that offers to restart it too.

use std::borrow::Cow;
use std::cell::RefCell;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::Theme;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, BorrowAppContext as _, Bounds, Entity, Focusable as _, QuitMode,
    WindowBounds, WindowOptions, px, size,
};

use crate::accounts::Profile;
use crate::desktop::APP_ID;
use crate::link::{Link, News, Opened, Welcome};
use crate::organization::SampleOrganizations;
use crate::source::{Failure, Sample};
use crate::update::{self, Ask, Banner, Stage};
use crate::{MailWindow, Setup, bind_keys, icons, look};

/// How often a window the new service does not understand looks whether it may restart: not over a message being
/// written.
const FREE: Duration = Duration::from_secs(2);

/// What the window's process keeps beside the window.
struct Shell {
    /// The service; none over the sample, or over a profile that did not open.
    link: Option<Arc<Link>>,
    exe: Option<PathBuf>,
    window: Option<(AnyWindowHandle, Entity<MailWindow>)>,
    /// The service's last welcome.
    service: Welcome,
    /// Why the restart into the new version failed.
    failed: Option<String>,
    /// The new window is starting: this one waits for its sign of life.
    restarting: bool,
}

type Shared = Rc<RefCell<Shell>>;

impl Shell {
    /// Whether the service moved on to a version this window's file already is.
    fn behind(&self) -> bool {
        self.exe
            .as_ref()
            .is_some_and(|exe| self.service.ahead_of(update::CURRENT, exe))
    }

    /// The banner's words: the window's own restart, else what the service says.
    fn stage(&self) -> Option<Stage> {
        if let Some(why) = &self.failed {
            Some(Stage::Failed(why.clone()))
        } else if self.behind() {
            Some(Stage::Ready(self.service.version.clone()))
        } else {
            self.service.stage.clone()
        }
    }
}

/// Opens the window: over the sample mailbox and an empty profile with `sample`, else over the profile's service,
/// started when none runs. With another window open, that one comes forward and this process ends.
pub fn run(sample: bool) -> ExitCode {
    let exe = std::env::current_exe().ok();
    let linked = if sample {
        None
    } else {
        match reach(exe.as_ref()) {
            Ok(Opened::Shown) => return ExitCode::SUCCESS,
            Ok(Opened::Window(link, news)) => Some((link, news)),
            Err(error) => {
                eprintln!("pmail: {error}; nada será guardado");
                None
            }
        }
    };
    let setup = match &linked {
        Some((link, _)) => {
            let service = link.remote();
            setup_over(service.clone(), service.clone(), service.clone(), service)
        }
        None => match apart(sample) {
            Ok(setup) => setup,
            Err(error) => {
                eprintln!("pmail: nem um perfil em memória abriu ({error})");
                return ExitCode::FAILURE;
            }
        },
    };
    let (link, news) = linked.unzip();
    let shell = Rc::new(RefCell::new(Shell {
        link,
        exe,
        window: None,
        service: Welcome::default(),
        failed: None,
        restarting: false,
    }));
    gpui_kit::application()
        .with_assets(icons::Assets)
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
            style(cx);
            cx.on_window_closed({
                let shell = shell.clone();
                move |cx, _| window_closed(&shell, cx)
            })
            .detach();
            follow_asks(&shell, cx);
            cx.spawn(async move |cx| {
                if !open(&shell, setup, cx).await {
                    return;
                }
                // A PMail restarted into a new version is up: the previous one may end.
                update::report_alive();
                if let Some(news) = news {
                    while let Ok(news) = news.recv().await {
                        cx.update(|cx| heard(&shell, news, cx));
                    }
                }
            })
            .detach();
        });
    ExitCode::SUCCESS
}

/// The profile's service.
fn reach(exe: Option<&PathBuf>) -> Result<Opened, Failure> {
    let folder = pmail_store::profile().ok_or("não há pasta de perfil (HOME ou APPDATA)")?;
    Link::open(&folder, exe.ok_or("o PMail não se achou")?)
}

/// A window with no service: over the sample, or over an empty profile in memory when the person's did not open.
fn apart(sample: bool) -> Result<Setup, Failure> {
    let store = pmail_store::Store::in_memory().map_err(|error| error.to_string())?;
    let profile = Arc::new(Profile::over(Arc::new(store)));
    Ok(if sample {
        let mailbox = Sample::new(chrono::Local::now().date_naive());
        let organizations = SampleOrganizations::new();
        setup_over(Arc::new(mailbox), profile.clone(), profile, Arc::new(organizations))
    } else {
        setup_over(profile.mailbox(), profile.clone(), profile.clone(), profile)
    })
}

fn setup_over(
    source: Arc<dyn crate::source::Mailbox>,
    accounts: Arc<dyn crate::source::Accounts>,
    books: Arc<dyn crate::source::AddressBooks>,
    organizations: Arc<dyn crate::organization::Organizations>,
) -> Setup {
    Setup {
        source,
        accounts,
        books,
        organizations,
        runner: Arc::new(crate::assistant::Headless),
        files: files_folder(),
        today: chrono::Local::now().date_naive(),
    }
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

/// Opens the window; whether it did. One that does not ends the process, and the service carries on.
async fn open(shell: &Shared, setup: Setup, cx: &mut AsyncApp) -> bool {
    let link = shell.borrow().link.clone();
    let opening = cx.update(|cx| {
        let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // The window's class: the desktop entry and the notifications carry the same name.
            app_id: Some(APP_ID.into()),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            let view = cx.new(|cx| {
                if let Some(link) = link {
                    // New mail is not announced while the person is looking at the window.
                    cx.observe_window_activation(window, move |_, window, _| link.front(window.is_window_active()))
                        .detach();
                }
                MailWindow::new(setup, window, cx)
            });
            window.focus(&view.focus_handle(cx), cx);
            view
        })
    });
    match opening.await {
        Ok(opened) => {
            shell.borrow_mut().window = Some(opened);
            true
        }
        // No logger is installed: a window that failed to open says so on stderr.
        Err(error) => {
            eprintln!("pmail: the window did not open: {error}");
            if let Some(link) = &shell.borrow().link {
                link.leave(false);
            }
            std::process::exit(1)
        }
    }
}

/// The window closed: this process ends, and the service hears that the person closed it.
fn window_closed(shell: &Shared, cx: &mut App) {
    if !cx.windows().is_empty() {
        return;
    }
    let state = shell.borrow();
    // While the next window starts, the service was already told.
    if let Some(link) = state.link.as_ref().filter(|_| !state.restarting) {
        link.leave(true);
    }
    cx.quit();
}

/// Does what the service told.
fn heard(shell: &Shared, news: News, cx: &mut App) {
    let window = shell.borrow().window.clone();
    match news {
        News::Still => {}
        News::Open(message) => {
            if let Some((handle, view)) = window {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
                if let Some(id) = message {
                    view.update(cx, |view, cx| view.reveal(id, cx));
                }
            }
        }
        News::Compose(draft) => {
            if let Some((handle, view)) = window {
                let _ = handle.update(cx, |_, window, cx| {
                    window.activate_window();
                    view.update(cx, |view, cx| view.open_draft(draft, window, cx));
                });
            }
        }
        News::Stage(stage) => {
            shell.borrow_mut().service.stage = stage;
            show_stage(shell, cx);
        }
        News::Welcome(service) => {
            let foreign = !service.understands();
            shell.borrow_mut().service = service;
            show_stage(shell, cx);
            if foreign && shell.borrow().behind() {
                restart_when_free(shell, cx);
            }
        }
        News::Quit => cx.quit(),
    }
}

fn show_stage(shell: &Shared, cx: &mut App) {
    let stage = shell.borrow().stage();
    cx.update_global::<Banner, _>(|banner, _| banner.stage = stage);
}

/// A window the new service does not understand can do nothing but restart: at once, or as soon as the message being
/// written is sent or put away.
fn restart_when_free(shell: &Shared, cx: &mut App) {
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        loop {
            let writing = cx.update(|cx| {
                let window = shell.borrow().window.clone();
                window.is_some_and(|(_, view)| view.read(cx).writing())
            });
            if !writing {
                return restart(&shell, cx).await;
            }
            cx.background_executor().timer(FREE).await;
        }
    })
    .detach();
}

/// Follows the banner's buttons: the service installs, and the window restarts itself.
fn follow_asks(shell: &Shared, cx: &mut App) {
    let (asks, heard) = async_channel::unbounded();
    cx.set_global(Banner::new(asks));
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        while let Ok(ask) = heard.recv().await {
            let (behind, link) = {
                let state = shell.borrow();
                (state.behind(), state.link.clone())
            };
            match ask {
                // "Tentar de novo" after a restart that failed asks to install what is already in place.
                Ask::Restart | Ask::Install if behind => restart(&shell, cx).await,
                Ask::Install => {
                    if let Some(link) = link {
                        link.install();
                    }
                }
                Ask::Restart => {}
            }
        }
    })
    .detach();
}

/// Gives this window's place to one of the version on disk: lets the service go, starts it and waits for its sign of
/// life, then ends. One that does not come up leaves this window as it was.
async fn restart(shell: &Shared, cx: &mut AsyncApp) {
    let (link, exe) = {
        let mut state = shell.borrow_mut();
        let (Some(link), Some(exe), false) = (state.link.clone(), state.exe.clone(), state.restarting) else {
            return;
        };
        state.restarting = true;
        (link, exe)
    };
    let started = cx
        .background_spawn(async move {
            link.leave(false);
            let started = update::start_and_wait(&exe, |_| {}).map_err(|error| error.to_string());
            if started.is_err()
                && let Err(error) = link.rejoin()
            {
                eprintln!("pmail: {error}");
            }
            started
        })
        .await;
    cx.update(|cx| match started {
        Ok(()) => cx.quit(),
        Err(error) => {
            eprintln!("pmail: the new window did not start: {error}");
            {
                let mut state = shell.borrow_mut();
                state.restarting = false;
                state.failed = Some(format!("{error}; esta janela continua na versão anterior"));
            }
            show_stage(shell, cx);
        }
    });
}

/// Where an opened attachment is written: the session's own runtime folder, which only this user reads and the system
/// empties at logout, else the temporary folder.
fn files_folder() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("pmail")
}
