//! PMail's desktop app.

use std::borrow::Cow;
use std::sync::Arc;

use gpui_kit::component::Theme;
use gpui_kit::{AppContext as _, Bounds, Focusable as _, WindowBounds, WindowOptions, px, size};
use pmail_app::exchange::{Exchange, ExchangeAccounts};
use pmail_app::prefs::{self, Prefs};
use pmail_app::source::{Mailbox, Sample};
use pmail_app::{MailWindow, Setup, bind_keys, icons, look};

fn main() {
    let today = chrono::Local::now().date_naive();
    // The Exchange account in the account file, else the sample inbox: a missing file is the normal first run.
    // `--sample` opens the sample even with an account, to try the app without touching the mailbox.
    let sample = std::env::args().any(|arg| arg == "--sample");
    let source: Arc<dyn Mailbox> = match if sample {
        Err(pmail_ews::Error::Unconfigured(String::new()))
    } else {
        Exchange::load()
    } {
        Ok(exchange) => Arc::new(exchange),
        Err(pmail_ews::Error::Unconfigured(_)) => Arc::new(Sample::new(today)),
        Err(error) => {
            eprintln!("pmail: a conta não carregou ({error}); abrindo a amostra");
            Arc::new(Sample::new(today))
        }
    };
    // The settings file is Thunderbird's prefs for this app; a missing or broken one opens with the defaults.
    let prefs_path = prefs::path();
    let prefs = prefs_path.as_deref().map_or_else(Prefs::default, Prefs::load);
    gpui_kit::application().with_assets(icons::Assets).run(move |cx| {
        gpui_kit::init(cx);
        bind_keys(cx);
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
        let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // The window's class: the tray finds PMail's window by it, and the desktop entry carries the same name.
            app_id: Some("dev.wsjunior.pmail".into()),
            ..Default::default()
        };
        let opening = gpui_kit::open_window(options, cx, move |window, cx| {
            let setup = Setup {
                source,
                accounts: Arc::new(ExchangeAccounts),
                prefs,
                prefs_path,
                files: files_folder(),
                today,
            };
            let view = cx.new(|cx| MailWindow::new(setup, window, cx));
            window.focus(&view.focus_handle(cx), cx);
            view
        });
        // No logger is installed: a window that failed to open says so on stderr and ends the app.
        cx.spawn(async move |cx| {
            if let Err(error) = opening.await {
                eprintln!("pmail: the window did not open: {error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

/// Where an opened attachment is written: the session's own runtime folder, which only this user reads and the system
/// empties at logout, else the temporary folder.
fn files_folder() -> std::path::PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map_or_else(std::env::temp_dir, std::path::PathBuf::from)
        .join("pmail")
}
