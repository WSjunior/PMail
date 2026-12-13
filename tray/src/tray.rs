//! The icon and its menu on a tao event loop (GTK underneath), as in PDesk: the icon is built once the loop runs
//! (`StartCause::Init`), the left click arrives through the AppIndicator's `activate` signal ([`crate::indicator`]),
//! and the inbox watch runs on its own thread, sending each new status back to this loop.

use crate::badge::{ICON_PNG, Rgba};
use crate::click::Clicks;
use crate::error::Error;
use crate::notify::Notifier;
use crate::status::Status;
use crate::{indicator, open, poll};
use std::sync::{Arc, mpsc};
use std::time::Instant;
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// What reaches the loop from other threads.
#[derive(Debug)]
enum UserEvent {
    Menu(MenuEvent),
    Status(Status),
}

/// Shows the icon and watches the inbox until "Sair". Never returns: the loop ends the process.
///
/// # Errors
/// [`Error::Icon`] when the icon does not decode, [`Error::Io`] when the watch thread does not start.
pub fn run(notifier: Option<Notifier>) -> Result<(), Error> {
    let plain = Rgba::decode(ICON_PNG)?;
    let icons = Icons {
        badged: icon(&plain.with_badge()?)?,
        plain: icon(&plain)?,
    };

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let menu_proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(Arc::new(move |event| {
        let _ = menu_proxy.send_event(UserEvent::Menu(event));
    })));

    let (check, checks) = mpsc::channel();
    let status_proxy = event_loop.create_proxy();
    std::thread::Builder::new().name("inbox-watch".into()).spawn(move || {
        poll::run(
            &checks,
            |status| drop(status_proxy.send_event(UserEvent::Status(status))),
            notifier.as_ref(),
        );
    })?;

    let menu = Menu::new();
    let open_item = MenuItem::new("Abrir PMail", true, None);
    let check_item = MenuItem::new("Verificar agora", true, None);
    let quit_item = MenuItem::new("Sair", true, None);
    menu.append_items(&[&open_item, &check_item, &PredefinedMenuItem::separator(), &quit_item])
        .map_err(|e| Error::Tray(e.to_string()))?;

    let mut status = Status::default();
    let mut tray: Option<TrayIcon> = None;
    let mut on_click = Some({
        let mut clicks = Clicks::default();
        let start = Instant::now();
        move || {
            if clicks.pass(start.elapsed()) {
                open::open_in_background();
            }
        }
    });

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => {
                // Built once the loop runs: https://github.com/tauri-apps/tray-icon/issues/90
                let built = TrayIconBuilder::new()
                    .with_id("pmail")
                    .with_menu(Box::new(menu.clone()))
                    .with_tooltip(status.tooltip())
                    .with_icon(icons.pick(status))
                    .build();
                match built {
                    Ok(icon) => {
                        if let Some(on_click) = on_click.take()
                            && let Err(e) = indicator::on_activate(&icon, on_click)
                        {
                            eprintln!("pmail-tray: a left click will not open PMail: {e}");
                        }
                        if let Err(e) = indicator::middle_click_opens_first_item(&icon) {
                            eprintln!("pmail-tray: no middle click: {e}");
                        }
                        set_tooltip(&icon, status);
                        tray = Some(icon);
                    }
                    Err(e) => {
                        eprintln!("pmail-tray: the tray icon was not created: {e}");
                        *control_flow = ControlFlow::Exit;
                    }
                }
            }
            Event::UserEvent(UserEvent::Status(new)) => {
                if new != status
                    && let Some(icon) = &tray
                {
                    if new.badged() != status.badged()
                        && let Err(e) = icon.set_icon(Some(icons.pick(new)))
                    {
                        eprintln!("pmail-tray: the icon was not updated: {e}");
                    }
                    set_tooltip(icon, new);
                }
                status = new;
            }
            Event::UserEvent(UserEvent::Menu(event)) => {
                if event.id == *open_item.id() {
                    open::open_in_background();
                } else if event.id == *check_item.id() {
                    let _ = check.send(());
                } else if event.id == *quit_item.id() {
                    tray = None;
                    *control_flow = ControlFlow::Exit;
                }
            }
            _ => {}
        }
    })
}

/// The icon with and without the unread dot, decoded once.
struct Icons {
    plain: Icon,
    badged: Icon,
}

impl Icons {
    fn pick(&self, status: Status) -> Icon {
        if status.badged() {
            self.badged.clone()
        } else {
            self.plain.clone()
        }
    }
}

fn icon(image: &Rgba) -> Result<Icon, Error> {
    Icon::from_rgba(image.pixels.clone(), image.width, image.height).map_err(|e| Error::Icon(e.to_string()))
}

fn set_tooltip(icon: &TrayIcon, status: Status) {
    let text = status.tooltip();
    if let Err(e) = icon.set_tooltip(Some(&text)) {
        eprintln!("pmail-tray: tooltip not set: {e}");
    }
    if let Err(e) = indicator::set_title(icon, &text) {
        eprintln!("pmail-tray: title not set: {e}");
    }
}
