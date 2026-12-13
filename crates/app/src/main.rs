//! PMail's desktop app.

use std::borrow::Cow;
use std::sync::Arc;

use gpui_kit::component::Theme;
use gpui_kit::{AppContext as _, Bounds, Focusable as _, WindowBounds, WindowOptions, px, size};
use pmail_app::accounts::Profile;
use pmail_app::instance::{self, Claim};
use pmail_app::source::{Mailbox, Sample};
use pmail_app::{MailWindow, Setup, bind_keys, icons, look};

fn main() {
    let today = chrono::Local::now().date_naive();
    // The profile in its folder; one that does not open runs on an empty one in memory, and says why.
    let sample = std::env::args().any(|arg| arg == "--sample");
    // One PMail per profile: a second launch brings the first one's window forward and ends here, before it starts
    // syncing the same store.
    let primary = if sample {
        None
    } else {
        match pmail_store::profile().map(|folder| instance::claim(&folder)) {
            Some(Ok(Claim::Handed)) => return,
            Some(Ok(Claim::First(primary))) => Some(primary),
            Some(Err(error)) => {
                eprintln!("pmail: o perfil não ficou reservado para este processo ({error})");
                None
            }
            None => None,
        }
    };
    let profile = if sample {
        None
    } else {
        Profile::open()
            .map_err(|error| eprintln!("pmail: o perfil não abriu ({error}); nada será guardado"))
            .ok()
    };
    // `--sample` opens the sample mailbox over an empty profile, to try the app without touching the accounts.
    let profile = match profile {
        Some(profile) => profile,
        None => match pmail_store::Store::in_memory() {
            Ok(store) => Profile::over(Arc::new(store)),
            Err(error) => {
                eprintln!("pmail: nem um perfil em memória abriu ({error})");
                return;
            }
        },
    };
    let profile = Arc::new(profile);
    let source: Arc<dyn Mailbox> = if sample {
        Arc::new(Sample::new(today))
    } else {
        profile.mailbox()
    };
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
                accounts: profile.clone(),
                books: profile,
                files: files_folder(),
                today,
            };
            let view = cx.new(|cx| MailWindow::new(setup, window, cx));
            window.focus(&view.focus_handle(cx), cx);
            view
        });
        // No logger is installed: a window that failed to open says so on stderr and ends the app.
        cx.spawn(async move |cx| {
            let window = match opening.await {
                Ok((window, _)) => window,
                Err(error) => {
                    eprintln!("pmail: the window did not open: {error}");
                    cx.update(|cx| cx.quit());
                    return;
                }
            };
            let Some(primary) = primary else {
                return;
            };
            let (asked, asks) = async_channel::unbounded();
            // Serves for as long as the app runs.
            drop(primary.serve(move || {
                let _ = asked.send_blocking(());
            }));
            while asks.recv().await.is_ok() {
                let _ = cx.update_window(window, |_, window, _| window.activate_window());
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
