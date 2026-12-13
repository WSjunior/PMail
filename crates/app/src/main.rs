//! PMail's desktop app.

use std::borrow::Cow;

use gpui_kit::component::Theme;
use gpui_kit::{AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};
use pmail_app::{MailWindow, look, sample};

fn main() {
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(|cx| {
        gpui_kit::init(cx);
        if let Err(error) = cx
            .text_system()
            .add_fonts(look::FONTS.iter().map(|&font| Cow::Borrowed(font)).collect())
        {
            eprintln!("pmail: the embedded fonts did not load: {error}");
        }
        let theme = Theme::global_mut(cx);
        theme.font_family = look::TEXT.into();
        theme.mono_font_family = look::MONO.into();
        let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // The window's class: the tray finds PMail's window by it, and the desktop entry carries the same name.
            app_id: Some("dev.wsjunior.pmail".into()),
            ..Default::default()
        };
        let opening = gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| MailWindow::new(sample::inbox(), window, cx))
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
